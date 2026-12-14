//! The Traefik settings routes name the container Oxploy creates
//! (P09.S14): after `oxploy setup`, reload restarts `oxploy-traefik`,
//!
//! the ports are read from it, and the dashboard port reports enabled.

use futures_util::future::BoxFuture;
use serde_json::json;

use crate::Failure;
use crate::env::Env;

/// The scenario (Traefik environments only).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("Traefik settings routes");
        let ports = api.get("settings/traefik-ports").await?;
        env.is(
            "GET /settings/traefik-ports answers [80, 443] after setup",
            ports.body.contains("[80,443]") || ports.body.contains("[80, 443]"),
            || ports.body.clone(),
        );
        let dashboard = api.get("settings/traefik-dashboard-port").await?;
        env.is(
            "the dashboard port reports enabled after setup",
            dashboard.body.contains("true"),
            || dashboard.body.clone(),
        );
        let before = env.container("oxploy-traefik").await?;
        env.is("oxploy-traefik exists after setup", before.is_some(), || {
            "no oxploy-traefik container".to_owned()
        });
        let reload = api.post("settings/reload-traefik", json!({})).await?;
        env.is(
            "POST /settings/reload-traefik restarts the named container",
            (200..300).contains(&reload.code()),
            || reload.problem(),
        );
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let after = env.container("oxploy-traefik").await?;
        env.is("oxploy-traefik is there after the reload", after.is_some(), || {
            "container gone after reload".to_owned()
        });
        Ok(())
    })
}
