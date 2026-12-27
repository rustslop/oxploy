//! Task history and templates (P02.S08).
//!
//! Every long action appears in the history with its actor, target,
//! duration and outcome: a deploy by a user, by the deploy-by-token route
//! and by a signed webhook alike. A queued task cancelled through the
//! history ends cancelled. A saved template runs on demand, including a
//! backup template and a restore template.

use std::time::Duration;

use futures_util::future::BoxFuture;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

use super::steps::{
    DB_PASSWORD, READ_ROW, WRITE_ROW, deploy_database, git_app, pg_ready, project, psql,
    s3_answers, write_row,
};
use crate::Failure;
use crate::api::{
    ApiClient, ApplicationAction, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind,
};
use crate::env::Env;
use crate::git::{BRANCH, DOCKERFILE_REPO, PAGE};

/// The application's name.
const NAME: &str = "taskhist";

/// The webhook secret the scenario sets.
const WEBHOOK_SECRET: &str = "task-history-secret";

/// The Dockerfile behind a step long enough for a second deploy to queue.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 30\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// One task by id.
async fn task(api: &ApiClient, job_id: &str) -> Option<Value> {
    api.get(&format!("tasks/{job_id}")).await.ok()?.decode::<Value>().ok()
}

/// The status of one task.
async fn task_status(api: &ApiClient, job_id: &str) -> Option<String> {
    task(api, job_id).await?.get("status")?.as_str().map(str::to_owned)
}

/// The newest task of a kind whose actor type matches.
async fn newest_task(api: &ApiClient, kind: &str, actor_type: &str) -> Option<Value> {
    let answer = api.get(&format!("tasks?kind={kind}&per_page=50")).await.ok()?;
    let body = answer.decode::<Value>().ok()?;
    body.get("data")?
        .as_array()?
        .iter()
        .find(|one| {
            one.get("actor").and_then(|a| a.get("type")).and_then(Value::as_str) == Some(actor_type)
        })
        .cloned()
}

/// Wait until a task reaches a status.
async fn wait_status(
    env: &Env,
    api: &ApiClient,
    job_id: &str,
    status: &str,
    rounds: usize,
) -> bool {
    env.wait_for(rounds, Duration::from_secs(2), || async {
        task_status(api, job_id).await.as_deref() == Some(status)
    })
    .await
}

/// The hex HMAC-SHA256 signature of `body` under `secret`, as webhook
/// senders sign it.
fn signature(secret: &str, body: &[u8]) -> String {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return String::new();
    };
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// The scenario (P02.S08).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "task-history").await?;
        let app =
            git_app(env, &api, &project, NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
                .await?;

        env.section("A deploy by a user");
        let response = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the deploy is accepted with a job", &response.code(), &202);
        let job = env.need(
            "the job id",
            response
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let done = wait_status(env, &api, &job, "done", 90).await;
        let row = task(&api, &job).await;
        let ended = task_status(&api, &job).await;
        env.is("the deploy ends done", done, || format!("it is {ended:?}"));
        let actor_type = row
            .as_ref()
            .and_then(|one| one.get("actor"))
            .and_then(|a| a.get("type"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        env.is("its actor is the user", actor_type.as_deref() == Some("user"), || {
            format!("the actor was {actor_type:?}")
        });
        let target = row
            .as_ref()
            .and_then(|one| one.get("target"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        env.is(
            "its target names the application",
            target.as_deref().is_some_and(|t| t.contains(NAME)),
            || format!("the target was {target:?}"),
        );
        let duration = row
            .as_ref()
            .and_then(|one| one.get("duration_ms"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        env.is("its duration is recorded", duration > 0, || String::from("it was zero"));
        let result = row.as_ref().and_then(|one| one.get("result")).cloned();
        env.is("its result is recorded", result.as_ref().is_some_and(|r| !r.is_null()), || {
            String::from("it was null")
        });

        env.section("A deploy by token");
        let minted = api.post(&format!("applications/{}/refresh-token", app.id), json!({})).await?;
        env.eq("a deploy token is minted", &minted.code(), &200);
        let token = env.need(
            "the token",
            minted
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("refreshToken").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let anon = env.anonymous()?;
        let by_token = anon.post(&format!("deploy/{token}"), json!({})).await?;
        env.is("the by-token deploy is accepted", (200..300).contains(&by_token.code()), || {
            by_token.problem()
        });
        let seen = env
            .wait_for(90, Duration::from_secs(2), || async {
                newest_task(&api, "deploy", "deploy_token")
                    .await
                    .and_then(|one| one.get("status").and_then(Value::as_str).map(str::to_owned))
                    .as_deref()
                    == Some("done")
            })
            .await;
        let token_task = newest_task(&api, "deploy", "deploy_token").await;
        env.is("the by-token deploy ends done in the history", seen, || {
            String::from("no deploy_token task ended done")
        });
        let token_actor = token_task
            .as_ref()
            .and_then(|one| one.get("actor"))
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        env.is(
            "its actor names the application",
            token_actor.as_deref() == Some(app.id.as_str()),
            || format!("the actor id was {token_actor:?}"),
        );

        env.section("A deploy by webhook");
        let secret = api
            .send(
                reqwest::Method::PUT,
                &format!("applications/{}/manual-webhook/soft-serve", app.id),
                Some(json!({ "secret": WEBHOOK_SECRET }).to_string()),
                Duration::from_secs(30),
            )
            .await?;
        env.eq("a manual webhook secret is set", &secret.code(), &200);
        let payload = json!({
            "repository": { "name": DOCKERFILE_REPO },
            "ref": format!("refs/heads/{BRANCH}"),
            "commits": [{ "message": "history webhook" }],
        });
        let raw = payload.to_string();
        let http = env.http();
        let webhook = http
            .post(format!("{}soft-serve/webhook", env.api_base()))
            .header("x-softserve-event", "push")
            .header("x-softserve-signature", signature(WEBHOOK_SECRET, raw.as_bytes()))
            .body(raw)
            .timeout(Duration::from_secs(30))
            .send()
            .await;
        let triggered = webhook.is_ok_and(|r| r.status().is_success());
        env.is("the signed webhook is accepted", triggered, || String::from("it was refused"));
        let seen = env
            .wait_for(90, Duration::from_secs(2), || async {
                newest_task(&api, "deploy", "webhook")
                    .await
                    .and_then(|one| one.get("status").and_then(Value::as_str).map(str::to_owned))
                    .as_deref()
                    == Some("done")
            })
            .await;
        env.is("the webhook deploy ends done in the history", seen, || {
            String::from("no webhook task ended done")
        });

        env.section("Cancelling a queued task through the history");
        let concurrency =
            api.post("settings/builds-concurrency", json!({ "builds_concurrency": 1 })).await?;
        env.eq("builds concurrency is one", &concurrency.code(), &200);
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, "<h1>oxploy-e2e tasks slow</h1>\n"), ("Dockerfile", SLOW_DOCKERFILE)],
            "The slow version",
        )?;
        let first = api.application(&app.id, ApplicationAction::Deploy).await?;
        let job1 = env.need(
            "the first job id",
            first
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let running = env
            .wait_for(30, Duration::from_secs(2), || async {
                task_status(&api, &job1).await.as_deref() == Some("running")
            })
            .await;
        env.is("the first deploy is running", running, || String::from("it never ran"));
        let second = api.application(&app.id, ApplicationAction::Deploy).await?;
        let job2 = env.need(
            "the second job id",
            second
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let queued = task_status(&api, &job2).await;
        env.is("the second deploy waits queued", queued.as_deref() == Some("queued"), || {
            format!("it is {queued:?}")
        });
        let cancel = api.post(&format!("tasks/{job2}/cancel"), json!({})).await?;
        env.eq("the cancel is accepted", &cancel.code(), &200);
        let outcome = cancel.decode::<Value>().unwrap_or_default();
        env.is(
            "the outcome says cancelled",
            outcome.get("outcome").and_then(Value::as_str) == Some("cancelled"),
            || format!("the answer was {outcome}"),
        );
        let cancelled = task_status(&api, &job2).await;
        env.is("the task ends cancelled", cancelled.as_deref() == Some("cancelled"), || {
            format!("it is {cancelled:?}")
        });
        let stop =
            api.post(&format!("applications/{}/cancel-deployment", app.id), json!({})).await?;
        let _ = stop;
        let ended = wait_status(env, &api, &job1, "cancelled", 20).await;
        env.is("the running deploy is stopped to end the phase", ended, || {
            String::from("it never ended")
        });

        env.section("A template runs on demand");
        let template = api
            .post(
                "task-templates",
                json!({ "name": "deploy-history-app", "kind": "deploy", "target_id": app.id }),
            )
            .await?;
        env.eq("a deploy template is saved", &template.code(), &201);
        let template_id = env.need(
            "the template id",
            template
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let run = api.post(&format!("task-templates/{template_id}/run"), json!({})).await?;
        env.eq("the template run is accepted", &run.code(), &202);
        let run_job = env.need(
            "the template job id",
            run.decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let done = wait_status(env, &api, &run_job, "done", 90).await;
        env.is("the template's deploy ends done", done, || String::from("it never ended done"));

        env.section("Backup and restore templates (P02.S08)");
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
                name: "taskpg".to_owned(),
                app_name: "taskpg".to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment.clone(),
                ..CreateDatabase::default()
            },
        )
        .await?;
        let ready = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, "taskpg")).await;
        env.is("the database takes a connection", ready, || String::from("psql did not answer"));
        write_row(env, "taskpg").await?;
        let s3 = env.s3_url();
        let http = env.http();
        let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
        env.is("the S3 server answers", up, || format!("nothing answered on {s3}"));
        let _ = http.put(format!("{s3}/e2e-tasks")).timeout(Duration::from_secs(5)).send().await;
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
                bucket: "e2e-tasks".to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3,
                organization_id: organization,

                provider: None,
            })
            .await
            .map(|a| a.id),
        )?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: pg,
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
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
        let backup_template = api
            .post(
                "task-templates",
                json!({ "name": "backup-taskpg", "kind": "backup", "target_id": backup }),
            )
            .await?;
        env.eq("a backup template is saved", &backup_template.code(), &201);
        let backup_template_id = env.need(
            "the backup template id",
            backup_template
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let run = api.post(&format!("task-templates/{backup_template_id}/run"), json!({})).await?;
        env.eq("the backup template run is accepted", &run.code(), &202);
        let backup_job = env.need(
            "the backup job id",
            run.decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let done = wait_status(env, &api, &backup_job, "done", 60).await;
        let backup_ended = task_status(&api, &backup_job).await;
        env.is("the template backup ends done", done, || format!("it is {backup_ended:?}"));
        let files = api.backup_files(&backup).await;
        env.eq("the backup reached S3", &files.map_or(0, |f| f.total), &1);

        let _ = psql(env, "taskpg", "delete from keeps").await;
        let restore_template = api
            .post(
                "task-templates",
                json!({ "name": "restore-taskpg", "kind": "restore", "target_id": backup }),
            )
            .await?;
        env.eq("a restore template is saved", &restore_template.code(), &201);
        let restore_template_id = env.need(
            "the restore template id",
            restore_template
                .decode::<Value>()
                .ok()
                .and_then(|b| b.get("id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let run = api.post(&format!("task-templates/{restore_template_id}/run"), json!({})).await?;
        env.eq("the restore template run is accepted", &run.code(), &202);
        let restore_job = env.need(
            "the restore job id",
            run.decode::<Value>()
                .ok()
                .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
        )?;
        let done = wait_status(env, &api, &restore_job, "done", 60).await;
        let restore_ended = task_status(&api, &restore_job).await;
        env.is("the template restore ends done", done, || format!("it is {restore_ended:?}"));
        let back = env
            .wait_for(30, Duration::from_secs(3), || async {
                psql(env, "taskpg", READ_ROW).await.is_ok_and(|v| v.stdout.trim_end() == "42")
            })
            .await;
        env.is("the restore brings the row back", back, || {
            String::from("the row did not come back")
        });
        let _ = WRITE_ROW;
        Ok(())
    })
}
