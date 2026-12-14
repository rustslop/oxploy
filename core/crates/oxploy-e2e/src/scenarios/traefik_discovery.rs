//! Traefik discovery (P09.S11): a router written into the dynamic config
//! by hand, for a container Oxploy did not make the route for, is listed
//!
//! by the name of its container, and importing it makes a domain row
//! that routes.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario (Traefik environments only).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "discovery").await?;
        let app = image_app(env, &api, &project, "discapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;

        env.section("A foreign router");
        let host = "foreign.e2e.test";
        let dir = env.data_dir().join("traefik").join("dynamic");
        std::fs::create_dir_all(&dir)?;
        let foreign = format!(
            "http:\n  routers:\n    foreign:\n      rule: Host(`{host}`)\n      entryPoints: [web]\n      service: foreignsvc\n  services:\n    foreignsvc:\n      loadBalancer:\n        servers:\n          - url: http://{}:80\n",
            app.service()
        );
        std::fs::write(dir.join("foreign.yml"), foreign)?;
        env.eq(
            "the foreign router routes straight away",
            &env.wait_route(host, 200, 15).await,
            &200,
        );

        env.section("Discovery and import");
        // The router is listed by the name of the container it was read
        // from (the query names it; the default is Oxploy's own).
        let listed = api.get("servers/local/proxy/discovery?container=oxploy-traefik").await?;
        env.is(
            "discovery lists the foreign router as importable",
            listed.body.contains(host) && listed.body.contains("foreign"),
            || listed.body.clone(),
        );
        let imported = api
            .post(
                "servers/local/proxy/discovery/import",
                json!({
                    "application_id": app.id,
                    "routers": [{ "name": "foreign" }],
                    "confirm": true,
                }),
            )
            .await?;
        env.is("importing the router is accepted", (200..300).contains(&imported.code()), || {
            imported.problem()
        });
        env.eq(
            "the imported host routes through the proxy",
            &env.wait_route(host, 200, 15).await,
            &200,
        );
        Ok(())
    })
}
