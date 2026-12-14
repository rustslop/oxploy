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
use std::time::{Duration, Instant};

use super::steps::{
    DATABASE_DEPLOY, DB_PASSWORD, READ_ROW, pg_ready, project, psql, s3_answers,
    write_row,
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

/// The scenario: the loop above, for the minutes the environment allows.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let minutes = soak_minutes();
        let deadline = Instant::now() + Duration::from_secs(minutes * 60);
        let api = env.api()?;
        let remote = env.need("remote server id", env.remote_server())?;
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
        let ready = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, DB_NAME)).await;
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
            })
            .await
            .map(|answer| answer.id),
        )?;

        let node_b_name = {
            let docker = env.node(Node::B)?;
            let listed = docker
                .list_containers(Some(
                    bollard::query_parameters::ListContainersOptionsBuilder::default()
                        .all(true)
                        .build(),
                ))
                .await
                .map_err(|error| Failure::new(format!("node B containers: {error}")))?;
            listed
                .iter()
                .filter_map(|one| one.names.as_ref())
                .flatten()
                .map(|name| name.trim_start_matches('/').to_string())
                .find(|name| name.contains("remote"))
                .ok_or_else(|| Failure::new("node B's container was not listed"))?
        };
        let _ = node_b_name.clone();

        env.section(&format!("Soak loop ({minutes} minutes)"));
        let mut iteration = 0_u64;
        let mut failures: Vec<String> = Vec::new();
        while Instant::now() < deadline {
            iteration += 1;
            let label = format!("iteration {iteration}");
            let mut healthy = true;

            let response = api.application(&app, ApplicationAction::Deploy).await?;
            if !matches!(response.code(), 200 | 202) {
                failures.push(format!("{label}: deploy answered {}", response.code()));
                healthy = false;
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
                    let _ = env.kill_container_on(Node::B, &node_b_name).await;
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    let docker = env.node(Node::B)?;
                    let started = docker
                        .start_container(
                            &node_b_name,
                            None::<bollard::query_parameters::StartContainerOptions>,
                        )
                        .await;
                    if started.is_err() {
                        failures.push(format!("{label}: node B did not start again"));
                    }
                    tokio::time::sleep(Duration::from_secs(15)).await;
                }
                3 => {
                    env.terminate_server().await;
                    env.restart_server().await?;
                }
                _ => {}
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
        env.is(
            &format!("soak completed {iteration} iterations with no stuck work"),
            failures.is_empty(),
            || failures.join("; "),
        );
        Ok(())
    })
}
