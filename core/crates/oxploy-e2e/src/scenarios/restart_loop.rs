//! Restart-loop detection (P04.S08): a container killed over and over
//! is stopped at max_restart_count, ends exited, and sends exactly one
//! restart_limit_reached notification.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application's name.
const NAME: &str = "loopapp";

/// The recorded application status, read raw.
async fn app_status(api: &crate::api::ApiClient, id: &str) -> String {
    let Ok(answer) = api.get(&format!("applications/{id}")).await else {
        return String::new();
    };
    answer.decode::<Value>().map_or_else(
        |_| String::new(),
        |v| v["application_status"].as_str().unwrap_or_default().to_owned(),
    )
}

/// How many sink bodies are restart-limit notifications for this app.
fn limit_events(sink: &[Value], app: &str) -> usize {
    sink.iter()
        .filter(|body| {
            body["fields"]["event"] == "restart_limit_reached"
                && body["title"].as_str().is_some_and(|title| title.contains(app))
        })
        .count()
}

/// The scenario: deploy with a webhook listening and a low restart limit,
/// kill the container until the poller stops it, read the one notification.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "restart-loop").await?;
        let notification = env.need_id(
            "notification id",
            api.create_custom_notification("sink", &format!("{}/hook", env.sink_url()))
                .await
                .map(|n| n.notification_id),
        )?;
        let _ = notification;
        let settings = api.patch("settings", serde_json::json!({ "max_restart_count": 3 })).await?;
        env.is("max_restart_count is set to 3", (200..300).contains(&settings.code()), || {
            settings.problem()
        });
        // On standalone the app must be killed from inside: Docker treats
        // an outside `kill` of an unless-stopped container as a manual
        // stop and does not restart it, so its restart count never rises
        // and no loop exists to limit. Killing PID 1 from inside is a
        // crash, which Docker does restart (and count). WHOAMI has no
        // shell to do that from, so standalone runs alpine sleeping.
        let standalone = env.is_standalone();
        let image = if standalone { "alpine:3" } else { WHOAMI };
        let app = image_app(env, &api, &project, NAME, image).await?;
        if standalone {
            let saved = api
                .patch_application_raw(
                    &app.id,
                    serde_json::json!({ "command": "sh", "args": "-c \"sleep 3600\"" }),
                )
                .await?;
            env.eq("the sleeping command is saved", &saved.code(), &200);
        }

        env.section("A container that will not stay up");
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        // Kill it whenever it is back, until the poller has stopped it for
        // good (status exited) or the kills run out.
        let mut stopped = false;
        for _ in 0..8 {
            if app_status(&api, &app.id).await == "exited" {
                stopped = true;
                break;
            }
            let _ = env.wait_service(&app.service(), "1/1", 10).await;
            if standalone {
                // The exec dies with PID 1, so its own result says
                // nothing; what matters is that the container comes
                // back with one more restart counted.
                let _ = env.exec_in(&app.service(), &[], &["kill", "-9", "1"]).await;
            } else if env.kill_container_named(&app.service()).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(35)).await;
        }
        if !stopped {
            stopped = env
                .wait_for(20, Duration::from_secs(2), || async {
                    app_status(&api, &app.id).await == "exited"
                })
                .await;
        }
        let seen = app_status(&api, &app.id).await;
        env.is("the crash-looping application ends exited", stopped, || {
            format!("application_status reads {seen:?}")
        });
        let notified = env
            .wait_for(15, Duration::from_secs(2), || async {
                limit_events(&env.sink_json(), NAME) >= 1
            })
            .await;
        let sink_bodies = env.sink_count("");
        env.is("a restart-limit notification arrives", notified, || {
            format!("sink holds {sink_bodies} bodies, none a restart_limit_reached for {NAME}")
        });
        tokio::time::sleep(Duration::from_secs(35)).await;
        env.eq(
            "exactly one restart-limit notification is sent",
            &limit_events(&env.sink_json(), NAME),
            &1,
        );
        Ok(())
    })
}
