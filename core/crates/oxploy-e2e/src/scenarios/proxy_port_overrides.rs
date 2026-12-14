//! Proxy port overrides (P09.S17): saving the Traefik ports pair
//! recreates the proxy container bound on them, the saved pair is
//!
//! what `GET /settings/traefik-ports` answers, and the proxy serves
//! on the new host ports. (The setup-time entrypoint ports are
//! covered by the `patch_entrypoint_ports` unit tests.)

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario (Traefik environments only).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let proxy = env.proxy().to_owned();
        env.eq("the environment runs Traefik", proxy.as_str(), "traefik");
        let project = project(env, &api, "portover").await?;
        let app = image_app(env, &api, &project, "portapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        add_domain(&api, &app, &app.host()).await?;
        env.eq(
            "the domain routes on the default ports",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );

        env.section("Save the ports pair");
        let saved = api.post("settings/traefik-ports", json!({ "ports": [18080, 18443] })).await?;
        env.is("saving [18080, 18443] is accepted", (200..300).contains(&saved.code()), || {
            saved.problem()
        });
        let listed = api.get("settings/traefik-ports").await?;
        env.is(
            "GET /settings/traefik-ports answers the saved pair",
            listed.body.contains("18080") && listed.body.contains("18443"),
            || listed.body.clone(),
        );
        // The recreated proxy answers on its new host port.
        let Some(alt) = env.traefik_alt() else {
            env.fail("the alternate port was published", "no 18080 mapping");
            return Ok(());
        };
        let client = reqwest::Client::builder().build().unwrap_or_default();
        let mut status = 0u16;
        for _ in 0..30 {
            if let Ok(response) = client
                .get(format!("http://{alt}/"))
                .header(reqwest::header::HOST, app.host())
                .send()
                .await
            {
                status = response.status().as_u16();
            }
            if status == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.eq("the proxy answers on host port 18080 after the save", &status, &200);
        Ok(())
    })
}
