//! Cancelling a deployment (P02.S05).
//!
//! Cancelling while the build runs stops it within ten seconds, kills only
//! that build, removes its clone from the temp dir and leaves the previous
//! version serving. `kill-build` does the same to a running build. A cancel
//! asked for only once the service update has begun does not stop the
//! deploy: it ends `done` and the new version serves.

use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{add_domain, deploy_and_serve, git_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::env::Env;
use crate::git::{DOCKERFILE, DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// The application's name.
const NAME: &str = "cancelly";

/// What the second version of the page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// The Dockerfile of the slow version: the same page server, behind a step
/// that takes long enough to cancel inside.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 60\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// The job id a 202 answer carries.
fn job_id_of(response: &crate::api::Response) -> Option<String> {
    response.decode::<Value>().ok()?.get("job_id")?.as_str().map(str::to_owned)
}

/// The status of one task.
async fn task_status(api: &ApiClient, job_id: &str) -> Option<String> {
    api.get(&format!("tasks/{job_id}"))
        .await
        .ok()?
        .decode::<Value>()
        .ok()?
        .get("status")?
        .as_str()
        .map(str::to_owned)
}

/// The newest deployment id and status of an application.
async fn newest(api: &ApiClient, app_id: &str) -> Option<(String, Option<String>)> {
    let deployments = api.deployments(DeploymentKind::Application, app_id).await.ok()?;
    let newest = deployments.first()?;
    Some((newest.deployment_id.clone().unwrap_or_default(), newest.status.clone()))
}

/// The deployment id a job names, once its task row shows it.
async fn wait_deployment_id(env: &Env, api: &ApiClient, job_id: &str) -> Option<String> {
    let found = env
        .wait_for(30, Duration::from_secs(1), || async {
            api.get(&format!("tasks/{job_id}"))
                .await
                .ok()
                .and_then(|a| a.decode::<Value>().ok())
                .and_then(|one| one.get("deployment_id").and_then(Value::as_str).map(str::to_owned))
                .is_some()
        })
        .await;
    if found {
        api.get(&format!("tasks/{job_id}"))
            .await
            .ok()?
            .decode::<Value>()
            .ok()?
            .get("deployment_id")?
            .as_str()
            .map(str::to_owned)
    } else {
        None
    }
}

/// Deploy the slow version and wait until it is building. Returns the job
/// id and the deployment id.
async fn deploy_slow(
    env: &mut Env,
    api: &ApiClient,
    app_id: &str,
) -> Result<(String, String), Failure> {
    let response = api.application(app_id, ApplicationAction::Deploy).await?;
    if response.code() != 202 {
        return Err(env.abort(format!("the slow deploy was refused: {}", response.problem())));
    }
    let job_id = env.need("the slow deploy's job id", job_id_of(&response))?;
    let deployment_id =
        env.need("the slow deployment", wait_deployment_id(env, api, &job_id).await)?;
    let clone = env.temp_artifact("oxploy-build-", &deployment_id);
    let building = env.wait_for(75, Duration::from_secs(2), || async { clone.exists() }).await;
    if !building {
        return Err(env.abort("the slow deploy never started building"));
    }
    Ok((job_id, deployment_id))
}

/// Wait until a job ends `cancelled`, and how long that took.
async fn cancelled_within(env: &Env, api: &ApiClient, job_id: &str) -> (bool, Duration) {
    let started = Instant::now();
    let cancelled = env
        .wait_for(20, Duration::from_millis(500), || async {
            task_status(api, job_id).await.as_deref() == Some("cancelled")
        })
        .await;
    (cancelled, started.elapsed())
}

/// The scenario (P02.S05).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "cancel").await?;
        let app =
            git_app(env, &api, &project, NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
                .await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy_and_serve(env, &api, &app).await?;
        env.eq("the first deploy serves", &status, &200);
        env.eq("the first page serves", env.fetch(&app.host()).await.body.as_str(), FIRST_PAGE);
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, SECOND_PAGE), ("Dockerfile", SLOW_DOCKERFILE)],
            "The slow second version",
        )?;

        env.section("Cancel during the build");
        let (job, deployment) = deploy_slow(env, &api, &app.id).await?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        env.is("the clone is in the temp dir while the build runs", clone.exists(), || {
            format!("{} is not there", clone.display())
        });
        let answer =
            api.post(&format!("applications/{}/cancel-deployment", app.id), json!({})).await?;
        env.eq("the cancel is accepted", &answer.code(), &200);
        let (cancelled, took) = cancelled_within(env, &api, &job).await;
        let ended = task_status(&api, &job).await;
        env.is(
            "the job ends cancelled within ten seconds",
            cancelled && took < Duration::from_secs(10),
            || format!("it took {}s and ended {ended:?}", took.as_secs()),
        );
        let (_, deployment_status) =
            env.need("the cancelled deployment", newest(&api, &app.id).await)?;
        env.is(
            "its deployment is cancelled",
            deployment_status.as_deref() == Some("cancelled"),
            || format!("it is {deployment_status:?}"),
        );
        let gone = env.wait_for(10, Duration::from_secs(1), || async { !clone.exists() }).await;
        env.is("the clone leaves the temp dir", gone, || {
            format!("{} is still there", clone.display())
        });
        env.is(
            "no host process still runs the cancelled build",
            !env.host_ps_contains(&format!("oxploy-build-{deployment}")),
            || String::from("ps shows the build"),
        );
        env.eq(
            "the previous version still serves",
            env.fetch(&app.host()).await.body.as_str(),
            FIRST_PAGE,
        );

        env.section("kill-build during the build");
        let (job, deployment) = deploy_slow(env, &api, &app.id).await?;
        let clone = env.temp_artifact("oxploy-build-", &deployment);
        let answer = api.post(&format!("applications/{}/kill-build", app.id), json!({})).await?;
        env.eq("kill-build is accepted", &answer.code(), &200);
        let body = answer.decode::<Value>().unwrap_or_default();
        env.is(
            "kill-build asks the running job to stop",
            body.get("stopping") == Some(&json!(1)),
            || format!("the answer was {body}"),
        );
        let (cancelled, took) = cancelled_within(env, &api, &job).await;
        env.is(
            "the job ends cancelled within ten seconds",
            cancelled && took < Duration::from_secs(10),
            || format!("it took {}s", took.as_secs()),
        );
        let gone = env.wait_for(10, Duration::from_secs(1), || async { !clone.exists() }).await;
        env.is("the clone leaves the temp dir", gone, || {
            format!("{} is still there", clone.display())
        });
        env.eq(
            "the previous version still serves",
            env.fetch(&app.host()).await.body.as_str(),
            FIRST_PAGE,
        );

        env.section("A deploy that fails leaves no clone (P02.S10)");
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?
            .commit(&[("Dockerfile", "FROM busybox:1.37\nRUN exit 1\n")], "A broken build")?;
        let broken = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the broken deploy is accepted", &broken.code(), &202);
        let broken_job = env.need("the broken deploy's job id", job_id_of(&broken))?;
        let failed = env
            .wait_for(60, Duration::from_secs(2), || async {
                task_status(&api, &broken_job).await.as_deref() == Some("failed")
            })
            .await;
        let broken_ended = task_status(&api, &broken_job).await;
        env.is("the broken deploy ends failed", failed, || format!("it is {broken_ended:?}"));
        let (_, broken_deployment) =
            env.need("the broken deployment", newest(&api, &app.id).await)?;
        let _ = broken_deployment;
        let broken_clone = env.temp_artifact(
            "oxploy-build-",
            &newest(&api, &app.id).await.map(|one| one.0).unwrap_or_default(),
        );
        let gone =
            env.wait_for(10, Duration::from_secs(1), || async { !broken_clone.exists() }).await;
        env.is("the failed deploy's clone is gone", gone, || {
            format!("{} is still there", broken_clone.display())
        });

        env.section("A cancel asked for after the service update began finishes");
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?
            .commit(&[("Dockerfile", DOCKERFILE)], "The fast second version")?;
        let before = env.service(&app.service()).await?.and_then(|service| service.image);
        let response = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the fast deploy is accepted", &response.code(), &202);
        let job = env.need("the fast deploy's job id", job_id_of(&response))?;
        // The image on the service changes only once the deploy stopped
        // honouring cancels and began replacing the service.
        let updated = env
            .wait_for(100, Duration::from_millis(500), || async {
                env.service(&app.service())
                    .await
                    .ok()
                    .flatten()
                    .and_then(|service| service.image)
                    .is_some_and(|image| Some(&image) != before.as_ref())
            })
            .await;
        env.is("the service update began", updated, || {
            String::from("the service image never changed")
        });
        let answer =
            api.post(&format!("applications/{}/cancel-deployment", app.id), json!({})).await?;
        env.eq("the late cancel is accepted", &answer.code(), &200);
        let done = env
            .wait_for(60, Duration::from_secs(2), || async {
                task_status(&api, &job).await.as_deref() == Some("done")
            })
            .await;
        let ended = task_status(&api, &job).await;
        env.is("the deploy ends done, not cancelled", done, || format!("it ended {ended:?}"));
        let _ = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the new version serves", env.fetch(&app.host()).await.body.as_str(), SECOND_PAGE);
        Ok(())
    })
}
