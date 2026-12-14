//! CPU of a container from two samples (P12.S12).
//!
//! A container of the panel host busy for a minute shows the load in a
//! reading taken during it (`GET /swarm/apps/{service}/stats`, which reads
//! through `collect_one`'s two samples), and next to nothing in one taken
//! after it stops: the CPU in use, not the average since the container
//! started.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;
use tokio::time::sleep;

use super::steps::{deploy, image_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

/// The CPU percent of the app's task as the stats route answers it, where
/// it answers.
async fn cpu_of(api: &ApiClient, service: &str) -> Option<f64> {
    let answer = api.get(&format!("swarm/apps/{service}/stats")).await.ok()?;
    let body: Value = answer.decode().ok()?;
    body["stats"]
        .as_array()
        .and_then(|stats| stats.first())
        .and_then(|one| one["cpuPercent"].as_f64())
}

/// The scenario: idle reading, a busy minute read while it runs, then
/// idle again.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "cpu").await?;
        let app = image_app(env, &api, &project, "loadapp", "nginx:alpine").await?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
        }
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        let found = env.container(&app.service()).await?;
        let container = env.need("the task container", found.filter(|id| !id.is_empty()))?;

        env.section("Before the load");
        let idle = cpu_of(&api, &app.service()).await.unwrap_or(-1.0);
        env.is("an idle container reads next to nothing", (0.0..20.0).contains(&idle), || {
            format!("it read {idle}%")
        });

        env.section("During the load");
        // The busy loop runs in the container for forty seconds; the stats
        // are read while it runs, each reading spanning about a second.
        let load =
            env.exec(&container, &[], &["sh", "-c", "timeout 40 sh -c 'while true; do :; done'"]);
        let polling = async {
            let mut deepest = 0_f64;
            for _ in 0..16 {
                if let Some(cpu) = cpu_of(&api, &app.service()).await {
                    deepest = deepest.max(cpu);
                }
                sleep(Duration::from_secs(2)).await;
            }
            deepest
        };
        let (_load_outcome, deepest) = futures_util::join!(load, polling);
        env.is("the busy container reads the load", deepest >= 50.0, || {
            format!("the highest reading during the load was {deepest}%")
        });

        env.section("After the load");
        let mut idle_after = f64::MAX;
        for _ in 0..10 {
            if let Some(cpu) = cpu_of(&api, &app.service()).await {
                idle_after = idle_after.min(cpu);
            }
            if idle_after < 20.0 {
                break;
            }
            sleep(Duration::from_secs(2)).await;
        }
        env.is(
            "the container reads next to nothing after the load stops",
            idle_after < 20.0,
            || format!("the lowest reading after was {idle_after}%"),
        );
        Ok(())
    })
}
