//! Image auto-update (P05.S33, APP-020).
//!
//! A second digest pushed to the registry redeploys an application in
//! `redeploy` mode and only alerts (and records the digest) in
//! `notify` mode.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{App, accepted, create_registry, deploy, docker_build_push, image_app, project};
use crate::Failure;
use crate::api::{ApiClient, DeploymentKind};
use crate::env::Env;

/// The page of the first image.
const FIRST_PAGE: &str = "<h1>oxploy-e2e first</h1>\n";
/// The page of the second image, pushed under the same tag.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// Write a page-server image's build context into `dir` and push it as `tag`.
fn push_page(dir: &std::path::Path, tag: &str, page: &str) -> Result<(), Failure> {
    std::fs::create_dir_all(dir).map_err(Failure::from)?;
    let dockerfile = format!(
        "FROM busybox:1.37\nRUN mkdir -p /www && printf '%s' '{}' > /www/index.html\nCMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n",
        page.trim_end()
    );
    std::fs::write(dir.join("Dockerfile"), dockerfile).map_err(Failure::from)?;
    docker_build_push(dir, tag)
}

/// How many deployments an application has.
async fn deployment_count(api: &ApiClient, app_id: &str) -> usize {
    api.deployments(DeploymentKind::Application, app_id).await.map_or(0, |rows| rows.len())
}

/// The application row's recorded image digest, when it has one.
async fn image_digest(api: &ApiClient, app_id: &str) -> Option<String> {
    let row: Value = api.get(&format!("applications/{app_id}")).await.ok()?.decode().ok()?;
    row.get("image_digest").and_then(Value::as_str).map(str::to_owned)
}

/// The scenario: push v2, run the check, redeploy one app and alert on the other.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let registry_ref = env.start_registry_gateway().await?;
        let registry_id = create_registry(&api, "e2e-reg", &registry_ref.gateway).await?;
        let project = project(env, &api, "imageupdate").await?;
        let dir = env.work_dir().join("pageimg");
        let tag = format!("{}/pageapp:v1", registry_ref.gateway);
        // Pushed by the host daemon, which only allows plain HTTP on
        // loopback: the same registry, reached at 127.0.0.1. The digest
        // pushed is the one the gateway tag names for the DinD daemon.
        let push_tag = format!("{}/pageapp:v1", registry_ref.loopback);
        push_page(&dir, &push_tag, FIRST_PAGE)?;

        // The notification channel exists before anything registers, so the
        // notify-mode alert cannot be missed.
        let channel = api
            .post("notifications/custom", json!({ "name": "sink", "endpoint": format!("{}/hook", env.sink_url()), "events": { "image_update_available": true } }))
            .await.map_err(Failure::from)?;
        accepted("create the notification channel", &channel)?;

        let mut apps: Vec<App> = Vec::new();
        for (name, mode) in [("redeployapp", "redeploy"), ("notifyapp", "notify")] {
            let app = image_app(env, &api, &project, name, &tag).await?;
            let patched = api
                .patch(
                    &format!("applications/{}", app.id),
                    json!({ "registry_id": registry_id, "image_update_mode": mode }),
                )
                .await
                .map_err(Failure::from)?;
            accepted("set the registry and update mode", &patched)?;
            super::steps::add_domain(&api, &app, &app.host()).await?;
            apps.push(app);
        }
        let (redeploy_app, notify_app) = (&apps[0], &apps[1]);
        for app in &apps {
            let status = deploy(env, &api, app).await?;
            env.eq("the application deploys the first image", status.as_str(), "done");
        }
        let _ = env.wait_route(&redeploy_app.host(), 200, 30).await;
        let answer = env.fetch(&redeploy_app.host()).await;
        env.eq("the first page answers", answer.body.trim(), FIRST_PAGE.trim());

        env.section("Push a second digest under the same tag and run the check");
        push_page(&dir, &push_tag, SECOND_PAGE)?;
        let before_redeploy = deployment_count(&api, &redeploy_app.id).await;
        let before_notify = deployment_count(&api, &notify_app.id).await;
        let ran = api.post("applications/image-update/run", json!({})).await?;
        env.is("the run-now is accepted", (200..300).contains(&ran.code()), || ran.problem());

        let redeployed = env
            .wait_for(100, std::time::Duration::from_secs(3), || async {
                deployment_count(&api, &redeploy_app.id).await > before_redeploy
            })
            .await;
        env.is("redeploy mode queued a deploy", redeployed, || {
            "no new deployment queued".to_owned()
        });
        let waited = env.wait_deploy(DeploymentKind::Application, &redeploy_app.id, 200).await?;
        env.eq("the redeployed application ends done", waited.as_str(), "done");
        let _ = env.wait_route(&redeploy_app.host(), 200, 30).await;
        let answer = env.fetch(&redeploy_app.host()).await;
        env.eq("what answers is the second page", answer.body.trim(), SECOND_PAGE.trim());

        let _ = env
            .wait_for(10, std::time::Duration::from_secs(3), || async {
                deployment_count(&api, &notify_app.id).await > before_notify
            })
            .await;
        let after_notify = deployment_count(&api, &notify_app.id).await;
        env.eq("notify mode queued no deploy", &after_notify, &before_notify);
        let digest = image_digest(&api, &notify_app.id).await;
        let digest_ok = digest.as_deref().is_some_and(|d| d.starts_with("sha256:"));
        let digest_text = format!("{digest:?}");
        env.is("notify mode recorded the new digest", digest_ok, || digest_text);
        let alerted = env
            .wait_for(20, std::time::Duration::from_secs(3), || async {
                env.sink_json()
                    .iter()
                    .any(|body| body["fields"]["event"] == "image_update_available")
            })
            .await;
        env.is("the alert reached the subscribed channel", alerted, || {
            "no image_update_available event at the sink".to_owned()
        });
        Ok(())
    })
}
