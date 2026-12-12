//! No proxy: the environment was set up with `OXPLOY_E2E_PROXY=none`
//! (PRX-010). No proxy container runs, domains are stored as rows, and the
//! proxy status carries the warning the admin shows.

use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, add_domain, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: setup with no proxy leaves no proxy container behind.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("No proxy");
        let proxy = env.proxy().to_owned();
        env.eq("the environment was set up with no proxy", proxy.as_str(), &"none");
        let status = api.get("servers/local/proxy").await?;
        env.is(
            "the proxy status answers none with a warning",
            status.body.contains("none") && status.body.contains("warning"),
            || status.body.clone(),
        );
        let traefik = env.objects_named("oxploy-traefik").await?;
        env.is("no Traefik container was started", traefik.is_empty(), || format!("{traefik:?}"));
        let caddy = env.objects_named("oxploy-caddy").await?;
        env.is("no Caddy container was started", caddy.is_empty(), || format!("{caddy:?}"));

        let project = project(env, &api, "noneproxy").await?;
        let app = image_app(env, &api, &project, "noneapp", WHOAMI).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.pass("a domain is stored on a server with no proxy");

        let mut written = String::new();
        for dir in ["traefik/dynamic", "caddy/sites"] {
            if let Ok(entries) = std::fs::read_dir(env.data_dir().join(dir)) {
                for entry in entries.flatten() {
                    if let Ok(text) = std::fs::read_to_string(entry.path()) {
                        written.push_str(&text);
                    }
                }
            }
        }
        env.is("no route file was written for the domain", !written.contains(&app.host()), || {
            "a route file names the host".to_owned()
        });
        Ok(())
    })
}
