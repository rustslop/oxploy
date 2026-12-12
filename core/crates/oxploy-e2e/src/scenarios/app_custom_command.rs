//! A custom command and args saved on an application run as written
//! (P04.S02): sh -c with a quoted script stays one shell script, and
//! unbalanced quotes are rejected at save time with 422.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application's name.
const NAME: &str = "cmdapp";

/// The scenario: save a bad command (422), a good one (runs), read its log.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "custom-command").await?;
        let app = image_app(env, &api, &project, NAME, "alpine:3").await?;

        env.section("Custom command validation");
        for bad in [
            json!({ "command": "sh -c \"echo oops" }),
            json!({ "args": "-c \"echo oops" }),
            json!({ "command": "echo \\" }),
        ] {
            let answer = api.patch_application_raw(&app.id, bad.clone()).await?;
            env.eq(&format!("unbalanced command is rejected: {bad}"), &answer.code(), &422);
        }

        let saved = api
            .patch_application_raw(
                &app.id,
                json!({ "command": "sh", "args": "-c \"echo hi && sleep 100\"" }),
            )
            .await?;
        env.eq("a quoted command and args are saved", &saved.code(), &200);

        env.section("Custom command runs");
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys with a custom command", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        let said_hi = env
            .wait_for(15, Duration::from_secs(2), || async {
                env.container_logs(&app.service(), 20)
                    .await
                    .is_ok_and(|log| log.lines().any(|line| line.trim() == "hi"))
            })
            .await;
        let log = env.container_logs(&app.service(), 20).await.unwrap_or_default();
        env.is("the custom command ran as written (echo hi)", said_hi, || {
            format!("container log is: {}", log.lines().collect::<Vec<_>>().join(" | "))
        });
        let still_running =
            env.container_details(&app.service()).await.ok().flatten().is_some_and(|c| c.running);
        env.is("the custom command keeps running (sleep 100)", still_running, || {
            String::from("no running container carries the custom command")
        });
        Ok(())
    })
}
