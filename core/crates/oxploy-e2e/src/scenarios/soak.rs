//! P18.S04: the soak run (REL-005).
//!
//! For `OXPLOY_E2E_SOAK_MINUTES` (default 30) the scenario loops:
//! deploy the remote-node application, back the database up and restore
//! it, and on a rotation kill the panel (SIGKILL, then restart), kill
//! node B's daemon container (then start it again), or stop the panel
//! gracefully. After every iteration the deployment must be terminal,
//! the backup execution done, and the row readable. A 24-hour run is
//! `OXPLOY_E2E_SOAK_MINUTES=1440 just e2e soak` on the test bed; the
//! plan row records the longest run actually completed.

use futures_util::future::BoxFuture;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::steps::{
    DATABASE_DEPLOY, DB_PASSWORD, READ_ROW, pg_ready, project, psql, s3_answers, write_row,
};
use crate::api::{
    ApiClient, ApplicationAction, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind,
    DeploymentKind,
};
use crate::env::Env;
use crate::nodes::Node;
use crate::{E2eError, Failure};

const DB_NAME: &str = "soakpg";
const BUCKET: &str = "e2e-soak";

/// The Swarm service name of the soak application. Exited task containers
/// of this service are Docker Swarm's bounded task history (default 5),
/// not leaked containers.
const SOAK_SERVICE: &str = "oxploy-soak-app";
const SWARM_TASK_HISTORY_LIMIT: usize = 5;

async fn environment_of(api: &ApiClient, project: &str) -> Result<String, E2eError> {
    Ok(api.environments(project).await?.data.into_iter().next().map_or_default(|e| e.id))
}

/// The iteration budget, from the environment; the plan's 24 hours is 1440.
fn soak_minutes() -> u64 {
    std::env::var("OXPLOY_E2E_SOAK_MINUTES")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .filter(|minutes| *minutes > 0)
        .unwrap_or(30)
}

async fn newest_status(api: &ApiClient, kind: DeploymentKind, id: &str) -> Option<String> {
    api.deployments(kind, id)
        .await
        .ok()?
        .into_iter()
        .next()
        .and_then(|deployment| deployment.status)
}

/// How many tasks carry `status` (the list's total, first page).
async fn task_total(api: &ApiClient, status: &str) -> Option<u64> {
    let response = api.get(&format!("tasks?status={status}&per_page=1")).await.ok()?;
    let body: serde_json::Value = response.decode().ok()?;
    body.get("total")?.as_u64()
}

/// Exited containers on a daemon, with the Swarm service label when they
/// belong to one: what repeated deploys and chaos restarts must not leave
/// behind (P18.S04).
async fn exited_containers(docker: &bollard::Docker) -> Vec<(String, Option<String>)> {
    let Ok(listed) = docker
        .list_containers(Some(
            bollard::query_parameters::ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
    else {
        return Vec::new();
    };
    listed
        .iter()
        .filter(|one| {
            one.state
                .as_ref()
                .is_some_and(|state| format!("{state:?}").eq_ignore_ascii_case("Exited"))
        })
        .filter_map(|one| {
            let name = one.names.as_ref().and_then(|names| names.first()).cloned()?;
            let service = one
                .labels
                .as_ref()
                .and_then(|labels| labels.get("com.docker.swarm.service.name"))
                .cloned();
            Some((name, service))
        })
        .collect()
}

/// The scenario: the loop above, for the minutes the environment allows.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let minutes = soak_minutes();
        let deadline = Instant::now() + Duration::from_secs(minutes * 60);
        let api = env.api()?;
        let remote = env.need("remote server id", env.remote_server())?;
        // Swarm on node B, as provisioning does: the product deploys services there.
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, remote.address).await?;
        // Node B's container is on the host daemon, beside node A's; not on
        // node A itself (which is the daemon inside its own DinD container).
        let host_docker = env.host_docker()?.clone();
        let project = project(env, &api, "soak").await?;
        let environment = env.need_id("environment id", environment_of(&api, &project).await)?;

        env.section("Soak setup");
        let app = env.need_id(
            "application id",
            api.create_application(&crate::api::CreateApplication {
                name: "soak-app".to_owned(),
                project_id: project.clone(),
                server_id: Some(remote.id.clone()),
                source_type: Some(crate::api::Source::Docker),
                docker_image: Some("nginx:1.29".to_owned()),
                ..crate::api::CreateApplication::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let db = env.need_id(
            "postgres id",
            api.create_database(
                DatabaseKind::Postgres,
                &CreateDatabase {
                    name: DB_NAME.to_owned(),
                    app_name: DB_NAME.to_owned(),
                    database_name: Some("app".to_owned()),
                    database_user: Some("app".to_owned()),
                    database_password: DB_PASSWORD.to_owned(),
                    environment_id: environment.clone(),
                    ..CreateDatabase::default()
                },
            )
            .await
            .map(|answer| answer.id),
        )?;
        let db_deploy = api.deploy_database(DatabaseKind::Postgres, &db, DATABASE_DEPLOY).await?;
        env.is("managed Postgres deploys", matches!(db_deploy.code(), 200 | 202), || {
            db_deploy.problem()
        });
        let ready = env.wait_for(80, Duration::from_secs(3), || pg_ready(env, DB_NAME)).await;
        env.is("the database answers", ready, || "psql never answered".to_string());
        write_row(env, DB_NAME).await?;

        let s3 = env.s3_url();
        let http = env.http();
        let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
        env.is("the S3 server answers", up, || format!("nothing answered on {s3}"));
        let _ = http.put(format!("{s3}/{BUCKET}")).timeout(Duration::from_secs(5)).send().await;
        let organization = api
            .list_projects()
            .await?
            .data
            .into_iter()
            .next()
            .map_or_default(|one| one.organization_id);
        let destination = env.need_id(
            "destination id",
            api.create_destination(&CreateDestination {
                name: "soak-s3".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3.clone(),
                organization_id: organization,

                provider: None,
            })
            .await
            .map(|answer| answer.id),
        )?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: db.clone(),
                database: Some("app".to_owned()),
                schedule: None,
                retention: Some(5),
                destination_id: Some(destination),

                wal_archiving: None,
                replica_destination_id: None,
                service_name: None,
                compression_cpu_percentage: None,
                include_encryption_key: None,
            })
            .await
            .map(|answer| answer.id),
        )?;

        // Node B is a DinD container on node A's daemon; its name follows
        // the harness pattern (see the teardown inventory in the log).
        let node_b_name = format!("oxploy-e2e-{}-remote", env.run_id());

        env.section(&format!("Soak loop ({minutes} minutes)"));
        let mut iteration = 0_u64;
        let mut failures: Vec<String> = Vec::new();
        while Instant::now() < deadline {
            iteration += 1;
            let label = format!("iteration {iteration}");
            let mut healthy = true;

            // The API client carries no request timeout: on a wedged bed a
            // deploy POST can pend for tens of minutes (iteration 526 of
            // the 2026-12-14 run). Bound it so the loop records a failure
            // and moves on instead of hanging without progress.
            match tokio::time::timeout(
                Duration::from_secs(180),
                api.application(&app, ApplicationAction::Deploy),
            )
            .await
            {
                Ok(Ok(response)) if matches!(response.code(), 200 | 202) => {}
                Ok(Ok(response)) => {
                    failures.push(format!("{label}: deploy answered {}", response.code()));
                    healthy = false;
                }
                Ok(Err(error)) => {
                    failures.push(format!("{label}: deploy request: {error}"));
                    healthy = false;
                }
                Err(_) => {
                    failures.push(format!("{label}: deploy request timed out after 180 s"));
                    healthy = false;
                }
            }
            let status = env.wait_deploy(DeploymentKind::Application, &app, 100).await?;
            if status != "done" {
                failures.push(format!("{label}: deploy ended {status}"));
                healthy = false;
            }
            let newest = newest_status(&api, DeploymentKind::Application, &app).await;
            if newest.as_deref() == Some("running") {
                failures.push(format!("{label}: a deployment is still running after the wait"));
                healthy = false;
            }

            let backup_run = api.run_postgres_backup(&backup, Duration::from_secs(120)).await;
            match backup_run {
                Ok(response) if matches!(response.code(), 200 | 202) => {}
                Ok(response) => {
                    failures.push(format!("{label}: backup answered {}", response.code()));
                    healthy = false;
                }
                Err(error) => {
                    failures.push(format!("{label}: backup request: {error}"));
                    healthy = false;
                }
            }
            if healthy {
                let backed_up = env
                    .wait_for(20, Duration::from_secs(3), || async {
                        api.backup_files(&backup).await.is_ok_and(|files| files.total >= 1)
                    })
                    .await;
                if !backed_up {
                    failures.push(format!("{label}: no backup file reached S3"));
                    healthy = false;
                }
            }
            if healthy {
                match api.restore_backup(&backup, Duration::from_secs(180)).await {
                    Ok(response) if matches!(response.code(), 200 | 202) => {}
                    Ok(response) => {
                        failures.push(format!("{label}: restore answered {}", response.code()));
                        healthy = false;
                    }
                    Err(error) => {
                        failures.push(format!("{label}: restore request: {error}"));
                        healthy = false;
                    }
                }
            }
            if healthy {
                let value = psql(env, DB_NAME, READ_ROW).await?;
                let back = value.stdout.trim_end() == "42";
                if !back {
                    failures.push(format!(
                        "{label}: the row reads '{}' after restore",
                        value.stdout.trim_end()
                    ));
                    healthy = false;
                }
            }

            match iteration % 4 {
                1 => {
                    let killed = env.kill_server().await;
                    if !killed {
                        failures.push(format!("{label}: chaos kill found no server"));
                    }
                    env.restart_server().await?;
                }
                2 => {
                    // Stop node B's container on the host daemon (where it
                    // lives), wait until it really is stopped, then start it
                    // and wait until both its Docker daemon and sshd answer
                    // again. Node A's daemon is the one inside node A, so
                    // the earlier `env.node(Node::A)` calls could not see
                    // this container at all.
                    let docker = &host_docker;
                    let _ = docker
                        .stop_container(
                            &node_b_name,
                            None::<bollard::query_parameters::StopContainerOptions>,
                        )
                        .await;
                    let mut stopped = false;
                    for _ in 0..24 {
                        match docker
                            .inspect_container(
                                &node_b_name,
                                None::<bollard::query_parameters::InspectContainerOptions>,
                            )
                            .await
                        {
                            Ok(state) => {
                                if state.state.and_then(|s| s.running) == Some(false) {
                                    stopped = true;
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    let mut started_ok = false;
                    for _ in 0..3 {
                        if docker
                            .start_container(
                                &node_b_name,
                                None::<bollard::query_parameters::StartContainerOptions>,
                            )
                            .await
                            .is_ok()
                        {
                            started_ok = true;
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    }
                    if !stopped || !started_ok {
                        failures.push(format!("{label}: node B did not start again"));
                        healthy = false;
                    }
                    let mut node_b_back = false;
                    let wait_until = Instant::now() + Duration::from_secs(90);
                    while Instant::now() < wait_until {
                        let daemon = match env.node(Node::B) {
                            Ok(daemon) => {
                                tokio::time::timeout(Duration::from_secs(2), daemon.ping())
                                    .await
                                    .is_ok_and(|answer| answer.is_ok())
                            }
                            Err(_) => false,
                        };
                        let ssh = tokio::time::timeout(
                            Duration::from_secs(2),
                            tokio::net::TcpStream::connect((
                                remote.address,
                                crate::nodes::SSH_PORT,
                            )),
                        )
                        .await
                        .is_ok_and(|answer| answer.is_ok());
                        if daemon && ssh {
                            node_b_back = true;
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    if !node_b_back {
                        failures.push(format!("{label}: node B did not answer after restart"));
                        healthy = false;
                    }
                }
                3 => {
                    env.terminate_server().await;
                    env.restart_server().await?;
                }
                _ => {
                    // Kill the managed Postgres container (SIGKILL) and start
                    // it again on the same data; the row must still be there.
                    let docker = env.node(Node::A)?.clone();
                    let container =
                        crate::docker::container_id(&docker, DB_NAME).await.map_err(|error| {
                            Failure::new(format!("{label}: finding Postgres: {error}"))
                        })?;
                    if let Some(container) = container {
                        if let Err(error) = crate::docker::kill_container(&docker, &container).await
                        {
                            failures.push(format!("{label}: killing Postgres: {error}"));
                            healthy = false;
                        }
                        // Docker can report the kill done before the container
                        // leaves the running state. Wait for it to be stopped,
                        // then start it and confirm it is actually running: a
                        // start that races the kill would be accepted while the
                        // container stays exited afterwards.
                        let mut stopped = false;
                        for _ in 0..20 {
                            match docker
                                .inspect_container(
                                    &container,
                                    None::<bollard::query_parameters::InspectContainerOptions>,
                                )
                                .await
                            {
                                Ok(state) => {
                                    if state.state.and_then(|s| s.running) == Some(false) {
                                        stopped = true;
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                        if !stopped {
                            failures.push(format!("{label}: Postgres did not stop"));
                            healthy = false;
                        }
                        let mut restarted = false;
                        if stopped {
                            for _ in 0..10 {
                                if docker
                                    .start_container(
                                        &container,
                                        None::<bollard::query_parameters::StartContainerOptions>,
                                    )
                                    .await
                                    .is_ok()
                                {
                                    let running = docker
                                        .inspect_container(
                                            &container,
                                            None::<
                                                bollard::query_parameters::InspectContainerOptions,
                                            >,
                                        )
                                        .await
                                        .ok()
                                        .and_then(|state| state.state)
                                        .and_then(|state| state.running)
                                        == Some(true);
                                    if running {
                                        restarted = true;
                                        break;
                                    }
                                }
                                tokio::time::sleep(Duration::from_secs(1)).await;
                            }
                        }
                        if !restarted {
                            failures.push(format!("{label}: Postgres did not start again"));
                            healthy = false;
                        }
                        let alive = env
                            .wait_for(80, Duration::from_secs(3), || pg_ready(env, DB_NAME))
                            .await;
                        if alive {
                            match psql(env, DB_NAME, READ_ROW).await {
                                Ok(result) if result.stdout.trim_end() == "42" => {}
                                Ok(result) => {
                                    failures.push(format!(
                                        "{label}: the row reads '{}' after Postgres restart",
                                        result.stdout.trim_end()
                                    ));
                                    healthy = false;
                                }
                                Err(error) => {
                                    failures.push(format!(
                                        "{label}: reading the row after Postgres restart: {error}"
                                    ));
                                    healthy = false;
                                }
                            }
                        } else {
                            failures
                                .push(format!("{label}: Postgres did not answer after restart"));
                            healthy = false;
                        }
                    } else {
                        failures.push(format!("{label}: no Postgres container to kill"));
                        healthy = false;
                    }
                }
            }
            env.is(&label, healthy, || {
                failures
                    .iter()
                    .filter(|failure| failure.starts_with(&label))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            });
            if Instant::now() >= deadline {
                break;
            }
        }
        // The acceptance checks that only mean something at the end
        // (P18.S04): no jobs left queued or running, the row still there,
        // one last restore proven, and no leaked Docker objects on either
        // node — the stack teardown would hide all four afterwards.
        env.section("Final checks");
        // The last iteration may end just after the panel restarted: give its
        // workers a moment to claim and finish whatever survived on the queue.
        let drained = env
            .wait_for(60, Duration::from_secs(2), || async {
                task_total(&api, "queued").await == Some(0)
                    && task_total(&api, "running").await == Some(0)
            })
            .await;
        let queued = task_total(&api, "queued").await;
        let running = task_total(&api, "running").await;
        env.is("no queued jobs remain", drained && queued == Some(0), || {
            format!("queued tasks at the end: {queued:?}")
        });
        env.is("no running jobs remain", drained && running == Some(0), || {
            format!("running tasks at the end: {running:?}")
        });
        let final_restore = api.restore_backup(&backup, Duration::from_secs(180)).await;
        env.is(
            "the last backup still restores",
            matches!(&final_restore, Ok(response) if matches!(response.code(), 200 | 202)),
            || match &final_restore {
                Ok(response) => format!("restore answered {}", response.code()),
                Err(error) => format!("restore request: {error}"),
            },
        );
        let value = psql(env, DB_NAME, READ_ROW).await?;
        env.eq("the row is still there at the end", value.stdout.trim_end(), "42");
        for (label, node, allowed) in
            [("node A", Node::A, Vec::new()), ("node B", Node::B, vec![SOAK_SERVICE.to_owned()])]
        {
            let exited = exited_containers(env.node(node)?).await;
            let mut history: BTreeMap<String, usize> = BTreeMap::new();
            let mut leaked = Vec::new();
            for (name, service) in exited {
                match service.as_deref() {
                    Some(service) if allowed.iter().any(|allowed| allowed == service) => {
                        *history.entry(service.to_owned()).or_default() += 1;
                    }
                    _ => leaked.push(name),
                }
            }
            for (service, count) in &history {
                if *count > SWARM_TASK_HISTORY_LIMIT {
                    leaked.push(format!(
                        "{service}: {count} exited tasks, over the task history limit {SWARM_TASK_HISTORY_LIMIT}"
                    ));
                }
            }
            env.is(&format!("no exited containers leaked on {label}"), leaked.is_empty(), || {
                leaked.join(", ")
            });
        }
        env.is(
            &format!("soak completed {iteration} iterations with no stuck work"),
            failures.is_empty(),
            || failures.join("; "),
        );
        Ok(())
    })
}
