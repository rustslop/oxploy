//! The queue API (P02.S04) and deleting a deployment record (P02.S09).
//!
//! A queued job appears in `GET /deployments/queue` and is gone after
//! `clean-queues`, while a running job is untouched. Deleting the record of
//! a queued deployment cancels its job and the job never runs; deleting a
//! running one answers 409 and leaves both alone; deleting a finished one
//! answers 200.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{git_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, PAGE};

/// The application's name.
const NAME: &str = "queuedapi";

/// The Dockerfile: the page server behind a step that takes long enough
/// for a second deploy to wait in the queue.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 90\n\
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

/// The queue as `GET /deployments/queue` lists it for one application.
async fn queue_of(api: &ApiClient, app_id: &str) -> Vec<Value> {
    let Ok(answer) = api.get(&format!("deployments/queue?application_id={app_id}")).await else {
        return Vec::new();
    };
    let Ok(body) = answer.decode::<Value>() else { return Vec::new() };
    body.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Whether the deployments of an application still list `deployment_id`.
async fn listed(api: &ApiClient, app_id: &str, deployment_id: &str) -> bool {
    api.deployments(DeploymentKind::Application, app_id)
        .await
        .unwrap_or_default()
        .iter()
        .any(|one| one.deployment_id.as_deref() == Some(deployment_id))
}

/// The deployment id a job names, once its task row shows it.
async fn wait_deployment_id(env: &Env, api: &ApiClient, job_id: &str) -> Option<String> {
    let found = env
        .wait_for(30, Duration::from_secs(1), || async {
            deployment_id_of(api, job_id).await.is_some()
        })
        .await;
    if found { deployment_id_of(api, job_id).await } else { None }
}

/// The deployment id a job names.
async fn deployment_id_of(api: &ApiClient, job_id: &str) -> Option<String> {
    api.get(&format!("tasks/{job_id}"))
        .await
        .ok()?
        .decode::<Value>()
        .ok()?
        .get("deployment_id")?
        .as_str()
        .map(str::to_owned)
}

/// The scenario (P02.S04, P02.S09).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "queue-api").await?;
        let app =
            git_app(env, &api, &project, NAME, "dockerfile", &env.git_url_of(DOCKERFILE_REPO))
                .await?;
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, "<h1>oxploy-e2e queued api</h1>\n"), ("Dockerfile", SLOW_DOCKERFILE)],
            "The slow version",
        )?;
        let concurrency =
            api.post("settings/builds-concurrency", json!({ "builds_concurrency": 1 })).await?;
        env.eq("the builds concurrency is one", &concurrency.code(), &200);

        env.section("A running deploy and a queued one");
        let first = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the first deploy is accepted with a job", &first.code(), &202);
        let job1 = env.need("the first deploy's job id", job_id_of(&first))?;
        let deployment1 =
            env.need("the first deployment id", wait_deployment_id(env, &api, &job1).await)?;
        let clone1 = env.temp_artifact("oxploy-build-", &deployment1);
        let building = env.wait_for(75, Duration::from_secs(2), || async { clone1.exists() }).await;
        env.is("the first deploy is building", building, || String::from("it never ran"));
        let second = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("the second deploy is accepted with a job", &second.code(), &202);
        let job2 = env.need("the second deploy's job id", job_id_of(&second))?;

        env.section("The queue listing");
        let queue = queue_of(&api, &app.id).await;
        let has = |job_id: &str, status: &str| {
            queue.iter().any(|one| {
                one.get("id").and_then(Value::as_str) == Some(job_id)
                    && one.get("status").and_then(Value::as_str) == Some(status)
            })
        };
        env.is("the running job is listed as running", has(&job1, "running"), || {
            format!("the queue was {queue:?}")
        });
        env.is("the queued job is listed as queued", has(&job2, "queued"), || {
            format!("the queue was {queue:?}")
        });
        env.is(
            "no listing item carries a payload",
            queue.iter().all(|one| one.get("payload").is_none()),
            || String::from("a queue item showed its payload"),
        );
        let by_type = api.get("deployments/type/application").await?;
        env.eq("deployments by type lists application deployments", &by_type.code(), &200);
        let bogus = api.get("deployments/type/bogus").await?;
        env.eq("an unknown deployment type is a 400", &bogus.code(), &400);

        env.section("clean-queues cancels the queued job only");
        let cleaned = api.post(&format!("applications/{}/clean-queues", app.id), json!({})).await?;
        env.eq("clean-queues is accepted", &cleaned.code(), &200);
        let gone = env
            .wait_for(10, Duration::from_secs(1), || async {
                task_status(&api, &job2).await.as_deref() == Some("cancelled")
            })
            .await;
        let queued_status = task_status(&api, &job2).await;
        env.is("the queued job is cancelled", gone, || format!("it is {queued_status:?}"));
        let running = task_status(&api, &job1).await;
        env.is("the running job is untouched", running.as_deref() == Some("running"), || {
            format!("it is {running:?}")
        });
        let queue = queue_of(&api, &app.id).await;
        env.is(
            "the cancelled job leaves the listing",
            !queue.iter().any(|one| one.get("id").and_then(Value::as_str) == Some(job2.as_str())),
            || format!("the queue was {queue:?}"),
        );

        env.section("Deleting deployment records (P02.S09)");
        let third = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.eq("a third deploy is accepted", &third.code(), &202);
        let job3 = env.need("the third deploy's job id", job_id_of(&third))?;
        let dep3 =
            env.need("the third deployment id", wait_deployment_id(env, &api, &job3).await)?;
        let dep1 = deployment1.clone();
        let removed = api
            .send(
                reqwest::Method::DELETE,
                &format!("deployments/{dep3}"),
                None,
                Duration::from_secs(30),
            )
            .await?;
        env.eq("deleting a queued deployment answers 200", &removed.code(), &200);
        let body = removed.decode::<Value>().unwrap_or_default();
        env.is("it reports the job it cancelled", body.get("cancelled") == Some(&json!(1)), || {
            format!("the answer was {body}")
        });
        let cancelled = task_status(&api, &job3).await;
        env.is("its job is cancelled", cancelled.as_deref() == Some("cancelled"), || {
            format!("it is {cancelled:?}")
        });
        env.is("its row is gone", !listed(&api, &app.id, &dep3).await, || {
            String::from("it is still listed")
        });

        let refused = api
            .send(
                reqwest::Method::DELETE,
                &format!("deployments/{dep1}"),
                None,
                Duration::from_secs(30),
            )
            .await?;
        env.eq("deleting a running deployment answers 409", &refused.code(), &409);
        env.is("the running deployment's row stays", listed(&api, &app.id, &dep1).await, || {
            String::from("it was deleted")
        });
        let running = task_status(&api, &job1).await;
        env.is("the running job stays running", running.as_deref() == Some("running"), || {
            format!("it is {running:?}")
        });

        env.section("The running deploy finishes; the deleted one never runs");
        let done = env
            .wait_for(60, Duration::from_secs(3), || async {
                task_status(&api, &job1).await.as_deref() == Some("done")
            })
            .await;
        env.is("the first deploy ends done", done, || String::from("it never ended"));
        // Give a wrongly-resurrected third job a moment to show itself.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let third_status = task_status(&api, &job3).await;
        env.is(
            "the deleted deployment's job never ran",
            third_status.as_deref() == Some("cancelled"),
            || format!("it is {third_status:?}"),
        );

        let removed = api
            .send(
                reqwest::Method::DELETE,
                &format!("deployments/{dep1}"),
                None,
                Duration::from_secs(30),
            )
            .await?;
        env.eq("deleting a finished deployment answers 200", &removed.code(), &200);
        let body = removed.decode::<Value>().unwrap_or_default();
        env.is("it cancelled nothing", body.get("cancelled") == Some(&json!(0)), || {
            format!("the answer was {body}")
        });
        env.is("its row is gone", !listed(&api, &app.id, &dep1).await, || {
            String::from("it is still listed")
        });
        Ok(())
    })
}
