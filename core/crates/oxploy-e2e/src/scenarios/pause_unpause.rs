//! Pause and unpause (P04.S09): on a standalone server a paused app
//! stops answering, reads paused, and answers again after unpause;
//! on Swarm every pause answers 422.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project, stack_domain};
use crate::Failure;
use crate::api::{CreateCompose, DeploymentKind, UpdateCompose};
use crate::env::Env;

/// The application's name.
const NAME: &str = "pauseapp";

/// The recorded application status, read raw.
async fn app_status(api: &crate::api::ApiClient, id: &str) -> String {
    let Ok(answer) = api.get(&format!("applications/{id}")).await else {
        return String::new();
    };
    answer.decode::<serde_json::Value>().map_or_else(
        |_| String::new(),
        |v| v["application_status"].as_str().unwrap_or_default().to_owned(),
    )
}

/// POST an application action path and return its status code.
async fn post_action(api: &crate::api::ApiClient, path: &str) -> Result<u16, Failure> {
    let answer = api.post(path, json!({})).await.map_err(|e| Failure::new(e.to_string()))?;
    Ok(answer.code())
}

/// The scenario. On Swarm it proves the 422s; on standalone it proves the
/// freeze and resume of an app and of a compose stack.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "pause-unpause").await?;
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys", status.as_str(), "done");
        let code = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers", &code, &200);

        if env.is_standalone() {
            env.section("Pause freezes the app");
            let paused = post_action(&api, &format!("applications/{}/pause", app.id)).await?;
            env.is("pause is accepted", (200..300).contains(&paused), || paused.to_string());
            let read = app_status(&api, &app.id).await;
            env.eq("the application reads paused right away", read.as_str(), "paused");
            let stopped = env.wait_route(&app.host(), 0, 3).await;
            let still = env.route(&app.host()).await;
            env.is("a paused app stops answering", still != 200, || {
                format!("the proxy answered {still} (after {stopped}) while paused")
            });
            let polled = env
                .wait_for(8, Duration::from_secs(2), || async {
                    app_status(&api, &app.id).await == "paused"
                })
                .await;
            env.is("the status stays paused across a poll", polled, || {
                String::from("the status left paused during the poll window")
            });
            let resumed = post_action(&api, &format!("applications/{}/unpause", app.id)).await?;
            env.is("unpause is accepted", (200..300).contains(&resumed), || resumed.to_string());
            let code = env.wait_route(&app.host(), 200, 15).await;
            env.eq("the application answers again after unpause", &code, &200);
        } else {
            env.section("Swarm has no paused state");
            let paused = post_action(&api, &format!("applications/{}/pause", app.id)).await?;
            env.eq("pausing a Swarm application is 422", &paused, &422);
            let unpaused = post_action(&api, &format!("applications/{}/unpause", app.id)).await?;
            env.eq("unpausing a Swarm application is 422", &unpaused, &422);
            let code = env.route(&app.host()).await;
            env.eq("the application still answers", &code, &200);
        }

        env.section("A compose stack");
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: "pausestack".to_owned(),
                project_id: project.clone(),
                compose_source_type: Some("raw".to_owned()),
                ..CreateCompose::default()
            })
            .await
            .map(|c| c.id),
        )?;
        let updated = api
            .update_compose(
                &stack,
                &UpdateCompose {
                    compose_content: "services:\n  web:\n    image: traefik/whoami:v1.10\n"
                        .to_owned(),
                },
            )
            .await?;
        env.is("the stack is saved", (200..300).contains(&updated.code()), || updated.problem());
        stack_domain(&api, &stack, "web", "pausestack.e2e.test").await?;
        let deployed = api.deploy_compose(&stack).await?;
        env.is("the stack deploy is accepted", (200..300).contains(&deployed.code()), || {
            deployed.problem()
        });
        let stack_status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
        env.eq("the stack deploys", stack_status.as_str(), "done");
        let code = env.wait_route("pausestack.e2e.test", 200, 20).await;
        env.eq("the stack answers through the proxy", &code, &200);
        let paused = post_action(&api, &format!("compose/{stack}/pause")).await?;
        if env.is_standalone() {
            env.is("pausing the stack is accepted", (200..300).contains(&paused), || {
                paused.to_string()
            });
            let still = env.route("pausestack.e2e.test").await;
            env.is("a paused stack stops answering", still != 200, || still.to_string());
            let resumed = post_action(&api, &format!("compose/{stack}/unpause")).await?;
            env.is("unpausing the stack is accepted", (200..300).contains(&resumed), || {
                resumed.to_string()
            });
            let code = env.wait_route("pausestack.e2e.test", 200, 15).await;
            env.eq("the stack answers again after unpause", &code, &200);
        } else {
            env.eq("pausing a Swarm stack is 422", &paused, &422);
        }
        Ok(())
    })
}
