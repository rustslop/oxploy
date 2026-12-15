//! The application health monitor (P12.S07).
//!
//! An application whose health path always fails is restarted once per
//! policy, told on the webhook sink, and after the restart limit it
//! stops restarting and says so once; every check is listed through
//! the API.
//!
//! The application is nginx: its `/definitely-missing` answers 404 where
//! the probe expects the saved 200, and busybox wget in the image is the
//! HTTP client the probe falls back to.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::steps::{accepted, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application name, which the webhook has to name.
const NAME: &str = "sickapp";

/// The checks of the app as `GET .../results` answers them.
async fn results(api: &crate::api::ApiClient, app_id: &str) -> Vec<Value> {
    let Ok(answer) = api.get(&format!("applications/{app_id}/health-monitor/results")).await else {
        return Vec::new();
    };
    answer.decode().unwrap_or_default()
}

/// The scenario: deploy the sick app, hand it to the monitor, watch it
/// restart once, hit its limit, and stay down to one restart.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "health").await?;
        let notification = env.need_id(
            "notification id",
            api.create_custom_notification("sink", &format!("{}/hook", env.sink_url()))
                .await
                .map(|notification| notification.notification_id),
        )?;
        let enabled = api
            .patch(&format!("notifications/{notification}"), json!({ "app_unhealthy": true }))
            .await?;
        env.eq("the channel is opted into unhealthy events", &enabled.code(), &200);

        let app = image_app(env, &api, &project, NAME, "nginx:alpine").await?;
        let patched = api
            .patch_application_raw(
                &app.id,
                json!({
                    "health_check_enabled": false,
                    "health_check_type": "http",
                    "health_check_method": "GET",
                    "health_check_scheme": "http",
                    "health_check_host": "127.0.0.1",
                    "health_check_port": 80,
                    "health_check_path": "/definitely-missing",
                    "health_check_return_code": 200,
                }),
            )
            .await?;
        accepted("the health check of the application", &patched)?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {NAME} ended as {status}")));
        }
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;

        env.section("The policy");
        let saved = api
            .put(
                &format!("applications/{}/health-monitor", app.id),
                json!({ "failure_threshold": 2, "max_restarts": 1, "interval_secs": 15 }),
            )
            .await?;
        let saved: Value = saved.decode()?;
        env.is(
            "the policy is saved as asked",
            saved["failure_threshold"] == 2 && saved["max_restarts"] == 1,
            || format!("the answer is {saved}"),
        );

        env.section("The first restart");
        let restarted = env
            .wait_for(30, Duration::from_secs(3), || async {
                let runs = results(&api, &app.id).await;
                runs.iter().any(|run| run["restarted"] == true)
            })
            .await;
        env.is("a check restarts the failing application", restarted, || {
            "no check restarted the application".to_owned()
        });
        let told = env
            .wait_for(10, Duration::from_secs(2), || async {
                env.sink_json().iter().any(|body| body["fields"]["event"] == "app_unhealthy")
            })
            .await;
        env.is("the restart is told on the webhook sink", told, || {
            "no app_unhealthy event reached the sink".to_owned()
        });

        env.section("The limit");
        let policy = env
            .wait_for(40, Duration::from_secs(3), || async {
                let Ok(answer) = api.get(&format!("applications/{}/health-monitor", app.id)).await
                else {
                    return false;
                };
                let policy: Value = answer.decode().unwrap_or_default();
                policy["limit_reached"] == true
            })
            .await;
        env.is("the monitor stops at the restart limit and says so", policy, || {
            "limit_reached never read true".to_owned()
        });
        // More failing checks than the limit allows: still one restart.
        sleep(Duration::from_secs(45)).await;
        let runs = results(&api, &app.id).await;
        let restarts = runs.iter().filter(|run| run["restarted"] == true).count();
        env.eq("the application was restarted exactly once", &restarts, &1);
        let unhealthy = runs.iter().filter(|run| run["status"] == "unhealthy").count();
        env.is("the failing checks are listed with their status", unhealthy >= 3, || {
            format!("only {unhealthy} unhealthy checks are listed: {runs:?}")
        });
        Ok(())
    })
}
