//! A new version that fails its HTTP health check does not replace the
//! old one (P04.S03): the deploy is marked failed and the old version
//! keeps answering through the proxy.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application's name.
const NAME: &str = "healthapp";

fn health_patch(path: &str) -> serde_json::Value {
    json!({
        "health_check_enabled": true,
        "health_check_type": "http",
        "health_check_method": "GET",
        "health_check_scheme": "http",
        "health_check_host": "localhost",
        "health_check_port": 80,
        "health_check_path": path,
        "health_check_return_code": 200,
        "health_check_interval": 5,
        "health_check_timeout": 3,
        "health_check_retries": 3,
        "health_check_start_period": 5
    })
}

/// The scenario: serve, enable a good health check, break it, redeploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "bad-healthcheck").await?;
        let app = image_app(env, &api, &project, NAME, "nginx:alpine").await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Serving before the health check");
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys", status.as_str(), "done");
        let code = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers through the proxy", &code, &200);

        env.section("A good health check");
        let saved = api.patch_application_raw(&app.id, health_patch("/")).await?;
        env.eq("a good health check is saved", &saved.code(), &200);
        let status = deploy(env, &api, &app).await?;
        env.eq("the application redeploys with a good health check", status.as_str(), "done");
        let code = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application still answers", &code, &200);

        env.section("A health check the new version fails");
        let saved = api.patch_application_raw(&app.id, health_patch("/no-such-path")).await?;
        env.eq("the failing health check is saved", &saved.code(), &200);
        let status = deploy(env, &api, &app).await?;
        env.eq("the failing deploy is marked failed, not done", status.as_str(), "error");
        // Give a rollback (Swarm) or the removal of the new container
        // (standalone) a moment, then the old version must still answer.
        let code = env.wait_route(&app.host(), 200, 15).await;
        env.is("the old version keeps serving after the failed deploy", code == 200, || {
            format!("the proxy answered {code} for the host")
        });
        Ok(())
    })
}
