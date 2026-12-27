//! Killing or stopping the server while a deploy runs leaves no stuck state.
//!
//! The interrupted deploy is finished, released or failed by the restarted
//! server without anyone asking, what the deploy left in the temp dir goes,
//! and the queue goes on (P02.S06, P02.S12, P02.S14, P02.S15, P02.S18).
//!
//! Phases: a graceful stop during a build lets the job go back on the
//! queue and it finishes after the restart; a kill during a build is
//! recovered and finished; a kill, a restart and a cancel of the requeued
//! job removes its clone; a deploy with a registry login and an SSH key
//! leaves neither behind, by the graceful route or by the crash route; a
//! scheduled backup killed with the server fails with a reason and a
//! notification instead of vanishing.

use std::path::Path;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, add_domain, deploy_and_serve, deploy_database, git_app, pg_ready, project, psql,
    s3_answers,
};
use crate::Failure;
use crate::api::{
    ApiClient, ApplicationAction, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind,
    DeploymentKind, GenerateSshKey, SshKey,
};
use crate::env::Env;
use crate::git::{BRANCH, DOCKERFILE, DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// The application's name.
const NAME: &str = "crashy";

/// The registry application's name.
const REG_NAME: &str = "crashreg";

/// What the second version of the page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// What the third version of the page says.
const THIRD_PAGE: &str = "<h1>oxploy-e2e third</h1>\n";

/// What the fourth version of the page says.
const FOURTH_PAGE: &str = "<h1>oxploy-e2e fourth</h1>\n";

/// The Dockerfile behind a step that takes long enough for a kill, a stop
/// or a cancel to land inside the build.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 90\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// How long the restarted server gets to finish an interrupted deploy: 200
/// rounds, three seconds apart.
const RESUME_ROUNDS: usize = 200;

/// The job id a 202 answer carries.
fn job_id_of(response: &crate::api::Response) -> Option<String> {
    response.decode::<Value>().ok()?.get("job_id")?.as_str().map(str::to_owned)
}

/// One task of the history, by id.
async fn task(api: &ApiClient, job_id: &str) -> Option<Value> {
    api.get(&format!("tasks/{job_id}")).await.ok()?.decode::<Value>().ok()
}

/// The status of one task.
async fn task_status(api: &ApiClient, job_id: &str) -> Option<String> {
    task(api, job_id).await?.get("status")?.as_str().map(str::to_owned)
}

/// The newest deployment id of an application.
async fn newest_deployment(api: &ApiClient, app_id: &str) -> Option<String> {
    let deployments = api.deployments(DeploymentKind::Application, app_id).await.ok()?;
    deployments.first()?.deployment_id.clone()
}

/// The deployment id a job names, once its row exists.
async fn wait_deployment(env: &Env, api: &ApiClient, app_id: &str, job_id: &str) -> Option<String> {
    let found = env
        .wait_for(20, Duration::from_secs(1), || async {
            task(api, job_id)
                .await
                .and_then(|one| one.get("deployment_id").and_then(Value::as_str).map(str::to_owned))
                .is_some()
        })
        .await;
    if found {
        task(api, job_id)
            .await
            .and_then(|one| one.get("deployment_id").and_then(Value::as_str).map(str::to_owned))
    } else {
        newest_deployment(api, app_id).await
    }
}

/// Ask for a deploy and return its job id.
async fn ask_deploy(env: &Env, api: &ApiClient, app_id: &str) -> Result<String, Failure> {
    let response = api.application(app_id, ApplicationAction::Deploy).await?;
    if response.code() != 202 {
        return Err(env.abort(format!("the deploy was refused: {}", response.problem())));
    }
    env.need("the deploy's job id", job_id_of(&response))
}

/// Wait until a job runs and its clone is in the temp dir.
async fn wait_building(env: &Env, api: &ApiClient, job_id: &str, clone: &Path) -> bool {
    env.wait_for(75, Duration::from_secs(2), || async {
        task_status(api, job_id).await.as_deref() == Some("running") && clone.exists()
    })
    .await
}

/// Wait until a job ends, however it ends.
async fn wait_ended(env: &Env, api: &ApiClient, job_id: &str, rounds: usize) -> bool {
    env.wait_for(rounds, Duration::from_secs(2), || async {
        matches!(task_status(api, job_id).await.as_deref(), Some("done" | "failed" | "cancelled"))
    })
    .await
}

/// Wait until a job reaches `status`.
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

/// The scenario: stop, kill and cancel the server mid-deploy, phase by phase.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "crash").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, NAME, "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;
        let repo = env.need("the repository", env.git_repo(DOCKERFILE_REPO))?;

        env.section("Two versions of one application");
        let status = deploy_and_serve(env, &api, &app).await?;
        env.eq("the first deploy serves", &status, &200);
        env.eq(
            "what serves is the first page",
            env.fetch(&app.host()).await.body.as_str(),
            FIRST_PAGE,
        );
        repo.commit(&[(PAGE, SECOND_PAGE), ("Dockerfile", SLOW_DOCKERFILE)], "The second version")?;

        env.section("A graceful stop during a build (P02.S06, JOB-011)");
        let job = ask_deploy(env, &api, &app.id).await?;
        let deployment =
            env.need("the second deployment", wait_deployment(env, &api, &app.id, &job).await)?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        let building = wait_building(env, &api, &job, &clone).await;
        env.is("a deploy is building when the stop comes", building, || {
            String::from("it never built")
        });
        let stopped = env.terminate_server().await;
        env.is("the server stops gracefully, letting the job go", stopped, || {
            String::from("it had to be killed")
        });
        let gone = env.wait_for(10, Duration::from_secs(1), || async { !clone.exists() }).await;
        env.is("the let-go deploy's clone is removed", gone, || {
            format!("{} is still there", clone.display())
        });
        env.restart_server().await?;
        let done = wait_status(env, &api, &job, "done", RESUME_ROUNDS / 2).await;
        let ended = task_status(&api, &job).await;
        env.is("the released deploy finishes after the restart", done, || {
            format!("it is {ended:?}")
        });
        env.eq(
            "the application serves the second page",
            env.fetch(&app.host()).await.body.as_str(),
            SECOND_PAGE,
        );
        let gone = env.wait_for(10, Duration::from_secs(1), || async { !clone.exists() }).await;
        env.is("a finished deploy's clone is gone (P02.S10)", gone, || {
            format!("{} is still there", clone.display())
        });

        env.section("The server is killed during a deploy (P02.S06)");
        repo.commit(
            &[(PAGE, THIRD_PAGE), ("Dockerfile", &SLOW_DOCKERFILE.replace("sleep 90", "sleep 91"))],
            "The third version",
        )?;
        let job = ask_deploy(env, &api, &app.id).await?;
        let deployment =
            env.need("the third deployment", wait_deployment(env, &api, &app.id, &job).await)?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        let building = wait_building(env, &api, &job, &clone).await;
        env.is("a deploy is building when the server is killed", building, || {
            String::from("it never built")
        });
        env.eq(
            "the second version still serves when the server is killed",
            env.fetch(&app.host()).await.body.as_str(),
            SECOND_PAGE,
        );
        let killed = env.kill_server().await;
        env.is("the server is killed at once", killed, || {
            String::from("there was no server to kill")
        });
        env.restart_server().await?;
        let back = env
            .wait_for(60, Duration::from_secs(2), || async {
                matches!(
                    task_status(&api, &job).await.as_deref(),
                    Some("queued" | "running" | "done")
                )
            })
            .await;
        let ended = task_status(&api, &job).await;
        env.is("the interrupted deploy is back on the queue", back, || format!("it is {ended:?}"));
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, RESUME_ROUNDS).await?;
        env.is(
            "no deployment is left running after the crash",
            !matches!(status.as_str(), "running" | "timeout"),
            || format!("the newest deployment is {status}"),
        );
        env.eq(
            "the interrupted deploy is finished by the restarted server",
            status.as_str(),
            "done",
        );
        env.eq(
            "the application serves the page the interrupted deploy carried",
            env.fetch(&app.host()).await.body.as_str(),
            THIRD_PAGE,
        );
        repo.commit(&[("Dockerfile", DOCKERFILE)], "The third version, without the slow step")?;
        let job = ask_deploy(env, &api, &app.id).await?;
        let done = wait_status(env, &api, &job, "done", 60).await;
        env.is("a new deploy after the crash completes", done, || {
            String::from("it never ended done")
        });

        env.section("Killed, requeued, then cancelled (P02.S15, JOB-026)");
        repo.commit(
            &[
                (PAGE, FOURTH_PAGE),
                ("Dockerfile", &SLOW_DOCKERFILE.replace("sleep 90", "sleep 92")),
            ],
            "The fourth version",
        )?;
        let job = ask_deploy(env, &api, &app.id).await?;
        let deployment =
            env.need("the fourth deployment", wait_deployment(env, &api, &app.id, &job).await)?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        let building = wait_building(env, &api, &job, &clone).await;
        env.is("a deploy is building when the server is killed", building, || {
            String::from("it never built")
        });
        env.kill_server().await;
        env.restart_server().await?;
        // The job is requeued once its heartbeat goes stale and claimed again
        // at once when the slot is free, so cancellation lands on the second
        // run: it ends cancelled and its clone goes (the sweeper's own removal
        // for a job that never reruns is proven in the recovery DB tests).
        let reclaimed = env
            .wait_for(60, Duration::from_secs(2), || async {
                let one = task(&api, &job).await;
                one.as_ref()
                    .and_then(|o| o.get("attempt"))
                    .and_then(Value::as_i64)
                    .is_some_and(|a| a >= 2)
                    || task_status(&api, &job).await.as_deref() == Some("queued")
            })
            .await;
        let ended = task_status(&api, &job).await;
        env.is("the killed deploy is requeued and claimed again", reclaimed, || {
            format!("it is {ended:?}")
        });
        let answer = api.post(&format!("tasks/{job}/cancel"), json!({})).await?;
        env.is("the reclaimed job can be cancelled", (200..300).contains(&answer.code()), || {
            answer.problem()
        });
        let cancelled = wait_status(env, &api, &job, "cancelled", 30).await;
        let ended = task_status(&api, &job).await;
        env.is("the reclaimed job ends cancelled", cancelled, || format!("it is {ended:?}"));
        let gone = env.wait_for(15, Duration::from_secs(2), || async { !clone.exists() }).await;
        env.is("its clone is gone", gone, || format!("{} is still there", clone.display()));
        env.eq(
            "the third version still serves",
            env.fetch(&app.host()).await.body.as_str(),
            THIRD_PAGE,
        );

        env.section("A registry login and an SSH key (P02.S14, P02.S18)");
        registry_phases(env, &api, &project).await?;

        env.section("A scheduled backup killed with the server (P02.S12)");
        scheduled_backup_phase(env, &api, &project).await?;
        Ok(())
    })
}

/// The registry and SSH-key phases, on their own application.
async fn registry_phases(env: &mut Env, api: &ApiClient, project: &str) -> Result<(), Failure> {
    let port = env.start_registry().await?;
    let organization = api
        .list_projects()
        .await
        .map_or_default(|list| list.data.first().map_or_default(|p| p.organization_id.clone()));
    let registry = api
        .post(
            "registry",
            json!({
                "registry_name": "e2e-registry",
                "username": "any",
                "password": "any-password",
                "registry_url": format!("http://127.0.0.1:{port}"),
                "registry_type": "self-hosted",
                "organization_id": organization,
            }),
        )
        .await?;
    env.eq("a registry is stored", &registry.code(), &200);
    let registry_id = env.need(
        "the registry id",
        registry
            .decode::<Value>()
            .ok()
            .and_then(|b| b.get("id").and_then(Value::as_str).map(str::to_owned)),
    )?;
    let key = api
        .post_typed(
            "ssh-keys/generate",
            &GenerateSshKey { name: "e2e-git".to_owned(), organization_id: Some(organization) },
        )
        .await?;
    env.eq("an SSH key is generated", &key.code(), &200);
    let key: SshKey = key.decode()?;

    let regapp =
        git_app(env, api, project, REG_NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
            .await?;
    let patched =
        api.patch_application_raw(&regapp.id, json!({ "registry_id": registry_id })).await?;
    env.eq("the application knows its registry", &patched.code(), &200);
    let keyed = api
        .post(
            &format!("applications/{}/save-git-provider", regapp.id),
            json!({
                "custom_git_url": env.git_url_of(DOCKERFILE_REPO),
                "custom_git_branch": BRANCH,
                "custom_git_build_path": "/",
                "custom_git_ssh_key_id": key.id,
            }),
        )
        .await?;
    env.eq("the application knows its git key", &keyed.code(), &200);

    env.section("Graceful stop with a registry login (P02.S14)");
    let job = ask_deploy(env, api, &regapp.id).await?;
    let deployment =
        env.need("the registry deployment", wait_deployment(env, api, &regapp.id, &job).await)?;
    let clone = env.temp_artifact("oxploy-build-", &deployment);
    let login = env.temp_artifact("oxploy-registry-", &deployment);
    let git_key = env.temp_artifact("oxploy-git-key-", &deployment);
    let building = env
        .wait_for(40, Duration::from_secs(2), || async {
            task_status(api, &job).await.as_deref() == Some("running")
                && clone.exists()
                && login.exists()
        })
        .await;
    env.is("the build runs with a registry login beside it", building, || {
        format!("clone {} login {}", clone.exists(), login.exists())
    });
    env.is("the git key file is gone while the build runs", !git_key.exists(), || {
        String::from("it is still there")
    });
    let stopped = env.terminate_server().await;
    env.is("the server stops gracefully", stopped, || String::from("it had to be killed"));
    let gone = env
        .wait_for(10, Duration::from_secs(1), || async { !clone.exists() && !login.exists() })
        .await;
    env.is("neither the clone nor the registry login is left", gone, || {
        format!("clone {} login {}", clone.exists(), login.exists())
    });
    env.restart_server().await?;

    env.section("Killed, requeued, then cancelled with a registry login (P02.S18)");
    // The released job runs again after the restart and, its push to a
    // registry the build daemon cannot reach failing, ends. A fresh deploy
    // is then the one killed and cancelled while queued.
    let released = wait_ended(env, api, &job, 150).await;
    let ended = task_status(api, &job).await;
    env.is("the released registry deploy is picked up again and ends", released, || {
        format!("it is {ended:?}")
    });
    env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
        &[("Dockerfile", &SLOW_DOCKERFILE.replace("sleep 90", "sleep 94"))],
        "A slower still version",
    )?;
    let job2 = ask_deploy(env, api, &regapp.id).await?;
    let deployment2 = env.need(
        "the second registry deployment",
        wait_deployment(env, api, &regapp.id, &job2).await,
    )?;
    let clone2 = env.temp_artifact("oxploy-build-", &deployment2);
    let login2 = env.temp_artifact("oxploy-registry-", &deployment2);
    let git_key2 = env.temp_artifact("oxploy-git-key-", &deployment2);
    let building = env
        .wait_for(200, Duration::from_secs(2), || async {
            task_status(api, &job2).await.as_deref() == Some("running")
                && clone2.exists()
                && login2.exists()
        })
        .await;
    env.is("the fresh deploy is building with its login", building, || {
        format!("clone {} login {}", clone2.exists(), login2.exists())
    });
    env.is("its git key file is gone while the build runs", !git_key2.exists(), || {
        String::from("it is still there")
    });
    env.kill_server().await;
    env.restart_server().await?;
    let reclaimed = env
        .wait_for(60, Duration::from_secs(2), || async {
            let one = task(api, &job2).await;
            one.as_ref()
                .and_then(|o| o.get("attempt"))
                .and_then(Value::as_i64)
                .is_some_and(|a| a >= 2)
                || task_status(api, &job2).await.as_deref() == Some("queued")
        })
        .await;
    let ended = task_status(api, &job2).await;
    env.is("the killed registry deploy is reclaimed", reclaimed, || format!("it is {ended:?}"));
    let answer = api.post(&format!("tasks/{job2}/cancel"), json!({})).await?;
    env.is("the reclaimed job can be cancelled", (200..300).contains(&answer.code()), || {
        answer.problem()
    });
    let cancelled2 = wait_status(env, api, &job2, "cancelled", 30).await;
    let ended2 = task_status(api, &job2).await;
    env.is("the reclaimed registry job ends cancelled", cancelled2, || format!("it is {ended2:?}"));
    let gone = env
        .wait_for(10, Duration::from_secs(2), || async {
            !clone2.exists() && !login2.exists() && !git_key2.exists()
        })
        .await;
    env.is("clone, registry login and git key are all gone", gone, || {
        format!("clone {} login {} key {}", clone2.exists(), login2.exists(), git_key2.exists())
    });
    Ok(())
}

/// The scheduled-backup phase (P02.S12): a backup a cron puts on the queue
/// is failed with a reason and told of when the server is killed under it.
async fn scheduled_backup_phase(
    env: &mut Env,
    api: &ApiClient,
    project: &str,
) -> Result<(), Failure> {
    let environment = env.need_id(
        "environment id",
        async {
            Ok::<_, crate::E2eError>(
                api.environments(project).await?.data.into_iter().next().map_or_default(|e| e.id),
            )
        }
        .await,
    )?;
    let pg = deploy_database(
        env,
        api,
        DatabaseKind::Postgres,
        &CreateDatabase {
            name: "crashpg".to_owned(),
            app_name: "crashpg".to_owned(),
            database_name: Some("app".to_owned()),
            database_user: Some("app".to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            environment_id: environment.clone(),
            ..CreateDatabase::default()
        },
    )
    .await?;
    let ready = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, "crashpg")).await;
    env.is("the database takes a connection", ready, || String::from("psql did not answer"));
    // A table big enough for the dump to still run when the kill lands.
    let _ = psql(env, "crashpg", "create table big as select g, repeat('x', 500) as payload from generate_series(1, 200000) g").await;

    let s3 = env.s3_url();
    let http = env.http();
    let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
    env.is("the S3 server answers", up, || format!("nothing answered on {s3}"));
    let _ = http.put(format!("{s3}/e2e-crash-backup")).timeout(Duration::from_secs(5)).send().await;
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
            bucket: "e2e-crash-backup".to_owned(),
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
            schedule: Some("* * * * *".to_owned()),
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

    env.section("Killing the server under a scheduled backup");
    let mut killed_job: Option<String> = None;
    for _try in 0..3 {
        for _poll in 0..45 {
            let answer = api.get(&format!("tasks?kind=backup&actor_id={backup}&per_page=50")).await;
            let found = answer.ok().and_then(|a| a.decode::<Value>().ok()).and_then(|body| {
                body.get("data")?
                    .as_array()?
                    .iter()
                    .find(|one| one.get("status").and_then(Value::as_str) == Some("running"))
                    .and_then(|one| one.get("id").and_then(Value::as_str).map(str::to_owned))
            });
            if let Some(job_id) = found {
                killed_job = Some(job_id);
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        if killed_job.is_some() {
            break;
        }
    }
    let job = env.need("a running scheduled backup job", killed_job)?;
    env.kill_server().await;
    env.restart_server().await?;
    let failed = wait_status(env, api, &job, "failed", 90).await;
    let row = task(api, &job).await;
    let ended = task_status(api, &job).await;
    env.is("the interrupted scheduled backup is failed", failed, || format!("it is {ended:?}"));
    let error = row
        .as_ref()
        .and_then(|one| one.get("error"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    env.is("its reason says it was interrupted", error.starts_with("interrupted:"), || {
        format!("the error was {error:?}")
    });
    let actor = row.as_ref().and_then(|one| one.get("actor")).cloned();
    let actor_ok = actor.as_ref().and_then(|a| a.get("type")).and_then(Value::as_str)
        == Some("schedule")
        && actor.as_ref().and_then(|a| a.get("id")).and_then(Value::as_str)
            == Some(backup.as_str());
    env.is("the task history shows the schedule started it", actor_ok, || {
        format!("the actor was {actor:?}")
    });
    let told = env
        .wait_for(15, Duration::from_secs(2), || async {
            env.sink_json().iter().any(|one| one.to_string().contains(&job))
        })
        .await;
    env.is("the channels are told of the interrupted backup", told, || {
        String::from("no notification named the job")
    });
    Ok(())
}
