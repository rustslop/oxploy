//! Killing the server while a deploy runs leaves no stuck state: once the
//! server is back, the interrupted deploy is finished without anyone asking,
//! and the next deploy works.
//!
//! It waits for the verification pass: P02.S06 implemented the recovery on
//! 2026-12-02, and this has not been run against it yet.

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{accepted, add_domain, deploy, deploy_and_serve, git_app, project};
use crate::Failure;
use crate::api::{ApplicationAction, DeploymentKind, newest};
use crate::env::Env;
use crate::git::{DOCKERFILE, DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// The application's name.
const NAME: &str = "crashy";

/// What the second version of the page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// The Dockerfile of the second version: the same page server, behind a
/// step that takes long enough for the kill to land inside the deploy.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\n\
     RUN /bin/busybox sleep 90\n\
     COPY index.html /www/index.html\n\
     CMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// What the server writes to the deployment log once it has the repository,
/// right before it starts building.
const BUILDING: &str = "Cloned repository to";

/// How long the restarted server gets to finish the interrupted deploy: 200
/// rounds, three seconds apart.
const RESUME_ROUNDS: usize = 200;

/// The status of the application's newest deployment.
async fn newest_status(env: &Env, app: &str) -> Option<String> {
    let deployments = env.api().ok()?.deployments(DeploymentKind::Application, app).await.ok()?;
    newest(&deployments)?.status.clone()
}

/// The scenario: kill the server mid-deploy, restart it, watch the deploy resolve.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "crash").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, NAME, "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Two versions of one application");
        let status = deploy_and_serve(env, &api, &app).await?;
        env.eq("the first deploy serves", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what serves is the first page", answer.body.as_str(), FIRST_PAGE);
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?.commit(
            &[(PAGE, SECOND_PAGE), ("Dockerfile", SLOW_DOCKERFILE)],
            "The second version",
        )?;

        env.section("The server is killed during a deploy");
        let response = api.application(&app.id, ApplicationAction::Deploy).await?;
        accepted("deploy", &response)?;
        // The deployment row appears a moment after the request returns.
        let building = env
            .wait_for(20, Duration::from_secs(2), || async {
                newest_status(env, &app.id).await.as_deref() == Some("running")
                    && env.deployment_log(&app.id).contains(BUILDING)
            })
            .await;
        let (status, log) = (newest_status(env, &app.id).await, env.deployment_log(&app.id));
        env.is("a deploy is building when the server is killed", building, || {
            format!("the newest deployment is {status:?} and the log says: {log}")
        });
        let answer = env.fetch(&app.host()).await;
        env.eq(
            "the first version still serves when the server is killed",
            answer.body.as_str(),
            FIRST_PAGE,
        );
        let killed = env.kill_server().await;
        env.is("the server is killed at once", killed, || {
            String::from("there was no server to kill")
        });

        env.section("The server comes back");
        env.restart_server().await?;
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, RESUME_ROUNDS).await?;
        env.is(
            "no deployment is left running after the crash",
            !matches!(status.as_str(), "running" | "timeout"),
            || format!("10 minutes after the restart the newest deployment is {status}"),
        );
        env.eq(
            "the interrupted deploy is finished by the restarted server",
            status.as_str(),
            "done",
        );
        let answer = env.fetch(&app.host()).await;
        env.eq(
            "the application serves the page the interrupted deploy carried",
            answer.body.as_str(),
            SECOND_PAGE,
        );

        env.section("The queue goes on");
        // The slow step stays out of this one's way: what it proves is the queue, not the build.
        env.need("the repository", env.git_repo(DOCKERFILE_REPO))?
            .commit(&[("Dockerfile", DOCKERFILE)], "The second version, without the slow step")?;
        let status = deploy(env, &api, &app).await?;
        env.eq("a new deploy after the crash completes", status.as_str(), "done");
        Ok(())
    })
}
