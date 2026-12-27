//! Per-server build concurrency that queues, and the queue length limit
//! (P02.S02, P02.S11).
//!
//! With a build limit of one, three deploys of one application run one
//! after the other, in the order they were asked for, and none fails: the
//! second and third wait queued while the first builds. A fourth deploy
//! past the deployment queue limit is refused with 429, leaves no
//! deployment row behind and does not change the application (P02.S11).
//! A refused deploy of an application that cancels what it supersedes
//! leaves its older waiting deploy in the queue.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{git_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, PAGE};

/// The application's name.
const NAME: &str = "queued";

/// The name of the application that cancels what it supersedes.
const SUPERSEDING: &str = "superseding";

/// The Dockerfile: the page server behind a step that takes long enough
/// for the next deploys to be asked for and to wait in the queue.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 90\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// What the server writes to the deployment log once it has the repository,
/// right before it starts building.
const BUILDING: &str = "Cloned repository to";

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

/// How many deployments an application has.
async fn deployment_count(api: &ApiClient, app_id: &str) -> usize {
    api.deployments(DeploymentKind::Application, app_id).await.map_or(0, |list| list.len())
}

/// When a worker claimed a task, as the API writes it.
async fn started_at(api: &ApiClient, job_id: &str) -> Option<String> {
    task(api, job_id).await?.get("started_at")?.as_str().map(str::to_owned)
}

/// The application's status as the API reports it, so a change can be seen.
async fn application_status(api: &ApiClient, app_id: &str) -> Option<Value> {
    let application =
        api.get(&format!("applications/{app_id}")).await.ok()?.decode::<Value>().ok()?;
    application.get("application_status").or_else(|| application.get("status")).cloned()
}

/// The scenario (P02.S02, P02.S11).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "queue-concurrency").await?;
        let app =
            git_app(env, &api, &project, NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
                .await?;
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, "<h1>oxploy-e2e queued</h1>\n"), ("Dockerfile", SLOW_DOCKERFILE)],
            "The slow version",
        )?;

        env.section("One build at a time on one server, two waiting");
        let limit = api
            .post("settings/deployment-queue-limit", json!({ "deployment_queue_limit": 2 }))
            .await?;
        env.eq("the deployment queue limit is set to two", &limit.code(), &200);
        let concurrency =
            api.post("settings/builds-concurrency", json!({ "builds_concurrency": 1 })).await?;
        env.eq("the builds concurrency is set to one", &concurrency.code(), &200);

        let first = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the first deploy is accepted with a job", &first.code(), &202);
        let job1 = env.need("the first deploy's job id", job_id_of(&first))?;
        let building = env
            .wait_for(20, Duration::from_secs(2), || async {
                task_status(&api, &job1).await.as_deref() == Some("running")
                    && env.deployment_log(&app.id).contains(BUILDING)
            })
            .await;
        env.is("the first deploy is building", building, || {
            String::from("the first job never ran or its log never said it cloned")
        });

        let second = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the second deploy is accepted with a job", &second.code(), &202);
        let job2 = env.need("the second deploy's job id", job_id_of(&second))?;
        let third = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the third deploy is accepted with a job", &third.code(), &202);
        let job3 = env.need("the third deploy's job id", job_id_of(&third))?;

        let (status2, status3) = (task_status(&api, &job2).await, task_status(&api, &job3).await);
        env.is("the second deploy waits queued", status2.as_deref() == Some("queued"), || {
            format!("it is {status2:?}")
        });
        env.is("the third deploy waits queued", status3.as_deref() == Some("queued"), || {
            format!("it is {status3:?}")
        });

        env.section("Past the queue limit: refused, and nothing is left behind");
        let before =
            (deployment_count(&api, &app.id).await, application_status(&api, &app.id).await);
        let refused = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("a deploy past the queue limit is refused with 429", &refused.code(), &429);
        let problem = refused.decode::<Value>().unwrap_or_default();
        env.is("the refusal is problem+json", problem.get("status") == Some(&json!(429)), || {
            format!("the answer was {}", refused.problem())
        });
        let after =
            (deployment_count(&api, &app.id).await, application_status(&api, &app.id).await);
        env.eq("the refused deploy leaves no deployment row", &after.0, &before.0);
        env.is(
            "the refused deploy leaves the application status alone",
            after.1 == before.1,
            || format!("it was {:?}, now {:?}", before.1, after.1),
        );
        let (status2, status3) = (task_status(&api, &job2).await, task_status(&api, &job3).await);
        env.is(
            "the refused deploy cancels no queued deployment",
            status2.as_deref() == Some("queued"),
            || format!("it is {status2:?}"),
        );
        env.is(
            "the refused deploy cancels no queued deployment either",
            status3.as_deref() == Some("queued"),
            || format!("it is {status3:?}"),
        );

        env.section("A refused deploy supersedes nothing");
        let raised = api
            .post("settings/deployment-queue-limit", json!({ "deployment_queue_limit": 3 }))
            .await?;
        env.eq("the deployment queue limit is raised to three", &raised.code(), &200);
        let other = git_app(
            env,
            &api,
            &project,
            SUPERSEDING,
            "dockerfile",
            &env.git_url_of(DOCKERFILE_REPO),
        )
        .await?;
        let patched = api
            .patch_application_raw(&other.id, json!({ "cancel_superseded": "queued_and_running" }))
            .await?;
        env.eq("cancel superseded is turned on", &patched.code(), &200);
        let waiting = api.application(&other.id, ApplicationAction::Deploy).await?;
        env.eq("its first deploy is accepted", &waiting.code(), &202);
        let waiting = env.need("its first deploy's job id", job_id_of(&waiting))?;
        let lowered = api
            .post("settings/deployment-queue-limit", json!({ "deployment_queue_limit": 2 }))
            .await?;
        env.eq("the deployment queue limit is back at two", &lowered.code(), &200);
        let refused = api.application(&other.id, ApplicationAction::Deploy).await?;
        env.eq("its second deploy is refused with 429", &refused.code(), &429);
        let kept = task_status(&api, &waiting).await;
        env.is(
            "the refused deploy leaves the one it would supersede queued",
            kept.as_deref() == Some("queued"),
            || format!("it is {kept:?}"),
        );

        env.section("The three deploys run in order, none fails");
        let all_done = env
            .wait_for(150, Duration::from_secs(3), || async {
                task_status(&api, &job1).await.as_deref() == Some("done")
                    && task_status(&api, &job2).await.as_deref() == Some("done")
                    && task_status(&api, &job3).await.as_deref() == Some("done")
            })
            .await;
        let start1 = started_at(&api, &job1).await;
        let start2 = started_at(&api, &job2).await;
        let start3 = started_at(&api, &job3).await;
        let (end1, end2, end3) = (
            task_status(&api, &job1).await,
            task_status(&api, &job2).await,
            task_status(&api, &job3).await,
        );
        env.is("all three deploys end done", all_done, || {
            format!("the jobs ended {end1:?}, {end2:?} and {end3:?}")
        });
        env.is(
            "they started in the order they were asked for",
            start1.is_some() && start1 < start2 && start2 < start3,
            || format!("started at {start1:?}, {start2:?}, {start3:?}"),
        );
        Ok(())
    })
}
