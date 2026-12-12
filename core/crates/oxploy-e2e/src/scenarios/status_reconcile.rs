//! Status reconciliation (P04.S08): killing an application's container
//! flips its recorded status to exited within a poll or two, and a
//! preview deployment is reconciled the same way (P04.S10).

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application's name.
const NAME: &str = "statusapp";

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

/// The scenario: deploy, kill the container, watch the status follow,
/// then do the same to a preview deployment of the same application.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "status-reconcile").await?;
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;
        add_domain(&api, &app, &app.host()).await?;
        // A restart policy of none: a killed task stays down, so the
        // poller has something settled to report. A runtime that restarts
        // the container itself would keep the status at running.
        let saved = api
            .patch_application_raw(
                &app.id,
                json!({ "restart_policy_swarm": { "condition": "none" } }),
            )
            .await?;
        env.eq("the no-restart policy is saved", &saved.code(), &200);

        env.section("The application status follows its container");
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        let code = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers", &code, &200);
        if env.is_standalone() {
            // A standalone container restarts itself (unless-stopped), so
            // one kill only raises its restart count. Drive it to a low
            // restart limit instead: the poller then takes the restart
            // policy off and writes exited.
            let limit = api.patch("settings", json!({ "max_restart_count": 2 })).await?;
            env.is("max_restart_count is set to 2", (200..300).contains(&limit.code()), || {
                limit.problem()
            });
            for _ in 0..4 {
                if app_status(&api, &app.id).await == "exited" {
                    break;
                }
                let _ = env.kill_container_named(&app.service()).await;
                tokio::time::sleep(Duration::from_secs(35)).await;
            }
        } else {
            env.kill_container_named(&app.service()).await?;
        }
        let flipped = env
            .wait_for(35, Duration::from_secs(2), || async {
                app_status(&api, &app.id).await == "exited"
            })
            .await;
        let seen = app_status(&api, &app.id).await;
        env.is(
            "docker kill flips the application status to exited within 60 seconds",
            flipped,
            || format!("application_status reads {seen:?}"),
        );

        env.section("A preview deployment follows its container");
        let enabled = api
            .patch_application_raw(&app.id, json!({ "is_preview_deployments_active": true }))
            .await?;
        env.eq("preview deployments are enabled on the application", &enabled.code(), &200);
        let queued = api
            .post(
                &format!("applications/{}/preview-deploy", app.id),
                json!({
                    "branch": "feature-x",
                    "commit_sha": "0123456789abcdef0123456789abcdef01234567",
                    "pull_request_number": 7,
                    "pull_request_url": "https://example.invalid/pull/7"
                }),
            )
            .await?;
        env.is("the preview deploy is accepted", (200..300).contains(&queued.code()), || {
            queued.problem()
        });
        let body: serde_json::Value = queued.decode().unwrap_or_default();
        let preview_id = body["preview_id"].as_str().unwrap_or_default().to_owned();
        let subdomain = body["subdomain"].as_str().unwrap_or_default().to_owned();
        let running = env
            .wait_for(45, Duration::from_secs(2), || async {
                !preview_id.is_empty() && preview_status(&api, &preview_id).await == "running"
            })
            .await;
        let seen_preview = preview_status(&api, &preview_id).await;
        env.is("the preview reads running after its deploy", running, || {
            format!("preview status reads {seen_preview:?} (subdomain {subdomain})")
        });
        if running && !subdomain.is_empty() {
            if env.is_standalone() {
                for _ in 0..4 {
                    if preview_status(&api, &preview_id).await == "exited" {
                        break;
                    }
                    let _ = env.kill_container_named(&subdomain).await;
                    tokio::time::sleep(Duration::from_secs(35)).await;
                }
            } else {
                env.kill_container_named(&subdomain).await?;
            }
            let flipped_preview = env
                .wait_for(35, Duration::from_secs(2), || async {
                    preview_status(&api, &preview_id).await == "exited"
                })
                .await;
            let seen_preview = preview_status(&api, &preview_id).await;
            env.is(
                "docker kill flips the preview status to exited within 60 seconds",
                flipped_preview,
                || format!("preview status reads {seen_preview:?}"),
            );
        }
        Ok(())
    })
}

/// The recorded preview status, read raw.
async fn preview_status(api: &crate::api::ApiClient, id: &str) -> String {
    let Ok(answer) = api.get(&format!("preview-deployments/{id}")).await else {
        return String::new();
    };
    answer
        .decode::<serde_json::Value>()
        .map_or_else(|_| String::new(), |v| v["status"].as_str().unwrap_or_default().to_owned())
}
