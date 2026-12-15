//! Proxy watchdog (P09.S11): the proxy container stopped by hand
//! (`docker stop`, which its restart policy does not undo) is restarted
//!
//! by the watchdog and the host routes again.

use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario (any proxy with a watchdog: Traefik or Caddy).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "watchdog").await?;
        let app = image_app(env, &api, &project, "watchapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq(
            "the domain routes before the stop",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );

        env.section("Stop the proxy container");
        let proxy_name = if env.proxy() == "caddy" { "oxploy-caddy" } else { "oxploy-traefik" };
        let stopped = env.stop_container_named(proxy_name).await;
        env.is("the proxy container is stopped by hand", stopped.is_ok(), || {
            stopped.err().map_or_else(String::new, |e| e.message)
        });
        env.eq(
            "the host stops routing while the proxy is down",
            &env.wait_route(&app.host(), 0, 5).await,
            &0,
        );

        env.section("The watchdog brings it back");
        // The watchdog probes every 30 s and restarts after 3 failures:
        // allow about three minutes.
        let back = env.wait_route(&app.host(), 200, 90).await;
        env.eq("the watchdog restarts the proxy and the host routes again", &back, &200);
        Ok(())
    })
}
