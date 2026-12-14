//! Proxy operations (P09.S02): the version report, the Traefik overview,
//! an upgrade to a tag that cannot be pulled reverts with traffic
//! continuing, and the panel port cannot be closed from a request that
//! came in on the panel's own port.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI_ANSWERS, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// Poll `GET /tasks/{job_id}` until the job leaves queued/running.
async fn wait_task(env: &Env, api: &crate::api::ApiClient, job_id: &str, rounds: usize) -> String {
    let mut status = String::from("unknown");
    for _ in 0..rounds {
        match api.get(&format!("tasks/{job_id}")).await {
            Ok(answer) => {
                if let Ok(value) = answer.decode::<serde_json::Value>() {
                    status =
                        value.get("status").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
                }
            }
            Err(_) => {}
        }
        if !matches!(status.as_str(), "queued" | "running" | "unknown" | "") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
    status
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "proxyops").await?;
        let app = image_app(env, &api, &project, "opsapp", super::steps::WHOAMI).await?;

        env.section("Version and overview");
        let version = api.get("servers/local/proxy/version").await?;
        env.eq("the proxy version is reported", &version.code(), &200);
        env.is(
            "the version answer names the Traefik image",
            version.body.to_lowercase().contains("traefik"),
            || version.body.clone(),
        );
        let overview = api.get("servers/local/proxy/overview").await?;
        env.is(
            "the overview answers from the Traefik API inside the container",
            (200..300).contains(&overview.code()),
            || overview.problem(),
        );

        env.section("Deploy, then a bad upgrade");
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq(
            "the domain routes before the upgrade",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );
        let overview = api.get("servers/local/proxy/overview").await?;
        env.is("the overview lists the app's router", overview.body.contains(&app.host()), || {
            overview.body.clone()
        });

        let upgrade = api
            .post("servers/local/proxy/upgrade", json!({ "version": "9.9.9", "confirm": true }))
            .await?;
        env.is(
            "the upgrade to a nonexistent tag is queued",
            matches!(upgrade.code(), 200 | 202),
            || upgrade.problem(),
        );
        if let Ok(value) = upgrade.decode::<serde_json::Value>() {
            if let Some(job_id) = value.get("job_id").and_then(|v| v.as_str()) {
                let job_id = job_id.to_owned();
                let ended = wait_task(env, &api, &job_id, 60).await;
                env.is(
                    "the bad upgrade ends without success (the old proxy is kept)",
                    !matches!(ended.as_str(), "done" | "queued" | "running" | "unknown"),
                    || format!("proxy_upgrade job ended as {ended}"),
                );
            }
        }
        env.eq(
            "traffic continues through the proxy after the failed upgrade",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );
        let answer = env.fetch(&app.host()).await;
        env.is("the application still answers", answer.body.contains(WHOAMI_ANSWERS), || {
            answer.body.lines().next().unwrap_or_default().to_owned()
        });

        env.section("Panel port");
        let close = api.post("settings/panel-port", json!({ "enabled": false })).await?;
        env.is(
            "closing the panel port from the panel's own port is refused",
            close.code() >= 400,
            || close.problem(),
        );
        Ok(())
    })
}
