//! Domain toggle and the server wildcard domain (P09.S05): a disabled
//! domain answers 404 from the proxy and serves again once re-enabled;
//!
//! a wildcard domain set on the server is what generated domains use.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, add_domain, create_domain_raw, deploy, domain_id_of, image_app, project,
};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "domaintoggle").await?;
        let app = image_app(env, &api, &project, "toggleapp", WHOAMI).await?;

        env.section("Toggle");
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let created = create_domain_raw(
            &api,
            json!({
                "host": app.host(),
                "https": false,
                "port": 80,
                "certificate_type": "none",
                "application_id": app.id,
            }),
        )
        .await?;
        let domain_id = domain_id_of(&created)?;
        env.eq(
            "the domain routes while enabled",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );
        let off = api.post(&format!("domains/{domain_id}/toggle"), json!({})).await?;
        env.is("toggling off is accepted", (200..300).contains(&off.code()), || off.problem());
        env.eq(
            "a disabled domain answers 404 from the proxy",
            &env.wait_route(&app.host(), 404, 15).await,
            &404,
        );
        let on = api.post(&format!("domains/{domain_id}/toggle"), json!({})).await?;
        env.is("toggling back on is accepted", (200..300).contains(&on.code()), || on.problem());
        env.eq(
            "the domain serves again once re-enabled",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );

        env.section("Wildcard domain");
        let saved = api
            .send(
                reqwest::Method::PUT,
                "servers/local/wildcard-domain",
                Some(json!({ "wildcard_domain": "wild.example.com" }).to_string()),
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.is(
            "saving the wildcard domain is accepted",
            (200..300).contains(&saved.code()),
            || saved.problem(),
        );
        let generated =
            api.post("domains/traefik-me/generate", json!({ "app_name": "toggleapp" })).await?;
        env.is(
            "a generated domain is under the server wildcard",
            generated.body.contains("wild.example.com") && generated.body.contains("\"server\""),
            || generated.body.clone(),
        );
        let _ = add_domain(&api, &app, &app.host()).await;
        Ok(())
    })
}
