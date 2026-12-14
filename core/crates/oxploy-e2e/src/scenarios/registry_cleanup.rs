//! A registry login and an SSH key left in the temp dir (P02.S14, P02.S18).
//!
//! The same phases crash_recovery runs, alone so a failure here is quick to
//! read: a deploy with a registry login and an SSH key, stopped gracefully
//! mid-build, leaves neither its clone nor its login directory; killed
//! mid-build, reclaimed and cancelled, leaves no clone, login or key file.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{git_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, GenerateSshKey, SshKey};
use crate::env::Env;
use crate::git::{BRANCH, DOCKERFILE_REPO, PAGE};

/// The application's name.
const NAME: &str = "regclean";

/// The slow Dockerfile: the page server behind a long build step.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 90\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// The job id a 202 answer carries.
fn job_id_of(response: &crate::api::Response) -> Option<String> {
    response.decode::<Value>().ok()?.get("job_id")?.as_str().map(str::to_owned)
}

/// One task by id.
async fn task(api: &ApiClient, job_id: &str) -> Option<Value> {
    api.get(&format!("tasks/{job_id}")).await.ok()?.decode::<Value>().ok()
}

/// The status of one task.
async fn task_status(api: &ApiClient, job_id: &str) -> Option<String> {
    task(api, job_id).await?.get("status")?.as_str().map(str::to_owned)
}

/// The deployment id a job names, once its row exists.
async fn wait_deployment(env: &Env, api: &ApiClient, job_id: &str) -> Option<String> {
    let found = env
        .wait_for(30, Duration::from_secs(1), || async {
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
        None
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

/// The tail of an application's deployment log, for a failure line.
fn log_tail(env: &Env, app_id: &str) -> String {
    let log = env.deployment_log(app_id);
    let tail: String = log.chars().rev().take(900).collect::<String>().chars().rev().collect();
    format!("clone/login missing; log tail: {tail}")
}

/// The scenario (P02.S14, P02.S18).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "registry-cleanup").await?;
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

        let app =
            git_app(env, &api, &project, NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
                .await?;
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, "<h1>oxploy-e2e registry</h1>\n"), ("Dockerfile", SLOW_DOCKERFILE)],
            "The slow version",
        )?;
        let patched =
            api.patch_application_raw(&app.id, json!({ "registry_id": registry_id })).await?;
        env.eq("the application knows its registry", &patched.code(), &200);
        let keyed = api
            .post(
                &format!("applications/{}/save-git-provider", app.id),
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
        let job = ask_deploy(env, &api, &app.id).await?;
        let deployment =
            env.need("the registry deployment", wait_deployment(env, &api, &job).await)?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        let login = env.temp_artifact("oxploy-registry-", &deployment);
        let git_key = env.temp_artifact("oxploy-git-key-", &deployment);
        let building = env
            .wait_for(75, Duration::from_secs(2), || async {
                task_status(&api, &job).await.as_deref() == Some("running")
                    && clone.exists()
                    && login.exists()
            })
            .await;
        let ended = task_status(&api, &job).await;
        let tail = log_tail(env, &app.id);
        env.is("the build runs with a registry login beside it", building, || {
            format!("job is {ended:?}; {tail}")
        });
        env.is("the git key file is gone while the build runs", !git_key.exists(), || {
            String::from("it is still there")
        });
        let stopped = env.terminate_server().await;
        env.is("the server stops gracefully", stopped, || String::from("it had to be killed"));
        let gone = env
            .wait_for(15, Duration::from_secs(1), || async { !clone.exists() && !login.exists() })
            .await;
        env.is("neither the clone nor the registry login is left", gone, || {
            format!("clone {} login {}", clone.exists(), login.exists())
        });
        env.restart_server().await?;

        env.section("Killed, reclaimed, then cancelled with a registry login (P02.S18)");
        let released = wait_ended(env, &api, &job, 200).await;
        let ended = task_status(&api, &job).await;
        let tail = log_tail(env, &app.id);
        env.is("the released registry deploy is picked up again and ends", released, || {
            format!("it is {ended:?}; {tail}")
        });
        // A changed sleep step keeps this build out of the cache the released
        // run warmed: the login and clone must be there to be swept.
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[("Dockerfile", &SLOW_DOCKERFILE.replace("sleep 90", "sleep 93"))],
            "A slower still version",
        )?;
        let job2 = ask_deploy(env, &api, &app.id).await?;
        let deployment2 =
            env.need("the second registry deployment", wait_deployment(env, &api, &job2).await)?;
        let clone2 = env.temp_artifact("oxploy-build-", &deployment2);
        let login2 = env.temp_artifact("oxploy-registry-", &deployment2);
        let git_key2 = env.temp_artifact("oxploy-git-key-", &deployment2);
        let building = env
            .wait_for(75, Duration::from_secs(2), || async {
                task_status(&api, &job2).await.as_deref() == Some("running")
                    && clone2.exists()
                    && login2.exists()
            })
            .await;
        let ended2 = task_status(&api, &job2).await;
        let tail = log_tail(env, &app.id);
        env.is("the fresh deploy is building with its login", building, || {
            format!("job is {ended2:?}; {tail}")
        });
        env.is("its git key file is gone while the build runs", !git_key2.exists(), || {
            String::from("it is still there")
        });
        env.kill_server().await;
        env.restart_server().await?;
        let reclaimed = env
            .wait_for(60, Duration::from_secs(2), || async {
                let one = task(&api, &job2).await;
                one.as_ref()
                    .and_then(|o| o.get("attempt"))
                    .and_then(Value::as_i64)
                    .is_some_and(|a| a >= 2)
                    || task_status(&api, &job2).await.as_deref() == Some("queued")
            })
            .await;
        let ended2 = task_status(&api, &job2).await;
        env.is("the killed registry deploy is reclaimed", reclaimed, || {
            format!("it is {ended2:?}")
        });
        let answer = api.post(&format!("tasks/{job2}/cancel"), json!({})).await?;
        env.is("the reclaimed job can be cancelled", (200..300).contains(&answer.code()), || {
            answer.problem()
        });
        let cancelled2 = wait_status(env, &api, &job2, "cancelled", 30).await;
        let ended2 = task_status(&api, &job2).await;
        env.is("the reclaimed registry job ends cancelled", cancelled2, || {
            format!("it is {ended2:?}")
        });
        let gone = env
            .wait_for(15, Duration::from_secs(2), || async {
                !clone2.exists() && !login2.exists() && !git_key2.exists()
            })
            .await;
        env.is("clone, registry login and git key are all gone", gone, || {
            format!("clone {} login {} key {}", clone2.exists(), login2.exists(), git_key2.exists())
        });
        Ok(())
    })
}
