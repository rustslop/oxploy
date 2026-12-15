//! Proxy reconcile (P09.S11): a route file deleted by hand is written
//! again by `POST /servers/{id}/proxy/reconcile` and its job, and the
//!
//! host routes again with no other request naming it.

use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The route file of `app` under the proxy's config dir, whichever proxy
/// this environment runs.
fn route_file(env: &Env, app: &str) -> Option<std::path::PathBuf> {
    let dirs = [
        env.data_dir().join("traefik").join("dynamic"),
        env.data_dir().join("caddy").join("sites"),
    ];
    for dir in dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.contains(&app.to_lowercase()) {
                    return Some(entry.path());
                }
            }
        }
    }
    None
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "reconcile").await?;
        let app = image_app(env, &api, &project, "reconapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq("the domain routes", &env.wait_route(&app.host(), 200, 15).await, &200);

        env.section("Delete the route file by hand");
        let file = route_file(env, &app.name).or_else(|| route_file(env, &app.service()));
        let file = env.need("the app's route file", file)?;
        let removed = std::fs::remove_file(&file).is_ok();
        env.is("the route file is deleted", removed, || file.display().to_string());
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;

        env.section("Reconcile");
        let queued = api.post("servers/local/proxy/reconcile", serde_json::json!({})).await?;
        // 409: the startup reconcile (a minute after boot) is still in
        // flight and rewrites the file all the same; the check below is
        // on the file, not on which job wrote it.
        env.is(
            "the reconcile is queued (or the startup one is still running: 409)",
            matches!(queued.code(), 200 | 202 | 409),
            || queued.problem(),
        );
        let mut back = false;
        for _ in 0..30 {
            if file.exists() {
                back = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the route file is written again by the reconcile job", back, || {
            format!("{} still missing", file.display())
        });
        env.eq(
            "the host routes again after the reconcile",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );
        Ok(())
    })
}
