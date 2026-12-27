//! Missed-run recovery and scheduled cleanups (P02.S07, P02.S13).
//!
//! A backup whose cron time falls while the server is off runs exactly
//! once on boot, and not again on a restart soon after; a scheduled
//! command that fell due while off is told of, not run. The nightly
//! cleanup is a job on the queue: turning it on registers its cron in the
//! same request, and a cleanup run is in the task history.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{DB_PASSWORD, deploy_database, pg_ready, project, s3_answers};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind};
use crate::env::Env;

/// The bucket the backup goes to on the S3 server.
const BUCKET: &str = "e2e-catchup";

/// Seconds since the epoch, now.
fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Sleep until the wall clock reaches `target` epoch seconds.
async fn sleep_until(target: u64) {
    loop {
        let now = now_secs();
        if now >= target {
            return;
        }
        tokio::time::sleep(Duration::from_secs(target - now).min(Duration::from_secs(5))).await;
    }
}

/// The one-shot cron (UTC) for the minute boundary `ahead_minutes` from the
/// next boundary, and that boundary in epoch seconds.
fn one_shot_cron(ahead_minutes: u64) -> (String, u64) {
    let target = ((now_secs() / 60) + ahead_minutes) * 60;
    let minute = (target / 60) % 60;
    let hour = (target / 3600) % 24;
    (format!("{minute} {hour} * * *"), target)
}

/// The tasks of one kind started by one actor.
async fn tasks_of(api: &ApiClient, kind: &str, actor_id: &str) -> Vec<Value> {
    let Ok(answer) = api.get(&format!("tasks?kind={kind}&actor_id={actor_id}&per_page=50")).await
    else {
        return Vec::new();
    };
    let Ok(body) = answer.decode::<Value>() else { return Vec::new() };
    body.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Wait until a condition over the task list holds.
async fn wait_tasks(env: &Env, api: &ApiClient, kind: &str, actor_id: &str, rounds: usize) -> bool {
    env.wait_for(rounds, Duration::from_secs(2), || async {
        !tasks_of(api, kind, actor_id).await.is_empty()
    })
    .await
}

/// The scenario (P02.S07, P02.S13).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "catchup").await?;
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
        let pg = deploy_database(
            env,
            &api,
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: "catchpg".to_owned(),
                app_name: "catchpg".to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment.clone(),
                ..CreateDatabase::default()
            },
        )
        .await?;
        let ready = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, "catchpg")).await;
        env.is("the database takes a connection", ready, || String::from("psql did not answer"));

        let s3 = env.s3_url();
        let http = env.http();
        let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
        env.is("the S3 server answers", up, || format!("nothing answered on {s3}"));
        let _ = http.put(format!("{s3}/{BUCKET}")).timeout(Duration::from_secs(5)).send().await;
        let organization = api
            .list_projects()
            .await
            .map_or_default(|list| list.data.first().map_or_default(|p| p.organization_id.clone()));
        let destination = env.need_id(
            "destination id",
            api.create_destination(&CreateDestination {
                name: "s3".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3,
                organization_id: organization,

                provider: None,
            })
            .await
            .map(|a| a.id),
        )?;

        env.section("A backup and a command due while the server is off (P02.S07)");
        // Due three minute boundaries from now: registered while up, due
        // while off, caught up on the next boot.
        let (cron, due) = one_shot_cron(3);
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: pg,
                database: Some("app".to_owned()),
                schedule: Some(cron.clone()),
                retention: Some(3),
                destination_id: Some(destination),

                wal_archiving: None,
                replica_destination_id: None,
                service_name: None,
                compression_cpu_percentage: None,
                include_encryption_key: None,
            })
            .await
            .map(|a| a.id),
        )?;
        let _ = api.create_custom_notification("sink", &format!("{}/hook", env.sink_url())).await;
        let schedule = api
            .post("schedules", json!({ "name": "catchup-command", "cron_expression": cron, "command": "true", "schedule_type": "local-server", "service_id": "", "enabled": true }))
            .await?;
        env.eq("a scheduled command is saved for the missed window", &schedule.code(), &200);
        let before = tasks_of(&api, "backup", &backup).await.len();
        env.eq("no backup task yet", &before, &0);

        sleep_until(due - 15).await;
        let killed = env.kill_server().await;
        env.is("the server is off across the cron time", killed, || {
            String::from("there was no server to kill")
        });
        sleep_until(due + 3).await;
        env.restart_server().await?;

        let replayed = wait_tasks(env, &api, "backup", &backup, 90).await;
        env.is("the missed backup is put on the queue on boot", replayed, || {
            String::from("no backup task appeared")
        });
        let done = env
            .wait_for(60, Duration::from_secs(2), || async {
                tasks_of(&api, "backup", &backup)
                    .await
                    .iter()
                    .any(|one| one.get("status").and_then(Value::as_str) == Some("done"))
            })
            .await;
        env.is("the replayed backup runs to done", done, || String::from("it never ended done"));
        let files = api.backup_files(&backup).await;
        let total = files.map_or(0, |f| f.total);
        env.eq("the backup reached S3", &total, &1);
        let told = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.sink_json().iter().any(|one| one.to_string().contains("Missed run"))
            })
            .await;
        env.is("the missed scheduled command is told of", told, || {
            String::from("no sink event named the missed run")
        });

        env.section("Not again on a restart soon after (P02.S07)");
        env.kill_server().await;
        env.restart_server().await?;
        tokio::time::sleep(Duration::from_secs(15)).await;
        let after = tasks_of(&api, "backup", &backup).await.len();
        env.eq("the missed backup is not replayed twice", &after, &1);

        env.section("The nightly cleanup is a job (P02.S13)");
        let on = api.patch("settings", json!({ "enable_docker_cleanup": true })).await?;
        env.eq("the cleanup is turned on", &on.code(), &200);
        let cleanup = api.post("servers/local/cleanup", json!({})).await?;
        env.is("a cleanup is asked for", (200..300).contains(&cleanup.code()), || {
            cleanup.problem()
        });
        let ran = env
            .wait_for(60, Duration::from_secs(2), || async {
                let all = api
                    .get("tasks?kind=cleanup&per_page=50")
                    .await
                    .ok()
                    .and_then(|a| a.decode::<Value>().ok());
                all.and_then(|b| b.get("data")?.as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .any(|one| one.get("status").and_then(Value::as_str) == Some("done"))
            })
            .await;
        env.is("the cleanup job runs on a worker to done", ran, || {
            String::from("no cleanup task ended done")
        });
        Ok(())
    })
}
