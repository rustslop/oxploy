//! Domain options (P09.S12): one domain marked primary receives every
//! other domain's requests with path and query kept; the panel domain
//!
//! moves and an old address is removed; the on-demand TLS ask endpoint
//! answers for known hosts only.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, create_domain_raw, deploy, domain_id_of, http_get, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "domainopts").await?;
        let app = image_app(env, &api, &project, "optapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;

        env.section("Primary domain");
        let primary_host = "primary.e2e.test";
        let other_host = "other.e2e.test";
        let mut primary_id = String::new();
        for host in [primary_host, other_host] {
            let created = create_domain_raw(
                &api,
                json!({
                    "host": host,
                    "https": false,
                    "port": 80,
                    "certificate_type": "none",
                    "application_id": app.id,
                }),
            )
            .await?;
            env.is("a domain is accepted", (200..300).contains(&created.code()), || {
                created.problem()
            });
            if host == primary_host {
                primary_id = domain_id_of(&created)?;
            }
        }
        env.eq("the primary host routes", &env.wait_route(primary_host, 200, 15).await, &200);
        let marked = api.post(&format!("domains/{primary_id}/primary"), json!({})).await?;
        env.is(
            "marking the primary domain is accepted",
            (200..300).contains(&marked.code()),
            || marked.problem(),
        );
        let mut redirected = http_get(env, other_host, "/hello?x=1").await;
        for _ in 0..15 {
            if matches!(redirected.status, 301 | 308) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            redirected = http_get(env, other_host, "/hello?x=1").await;
        }
        env.is(
            "the other domain redirects permanently to the primary, path and query kept",
            matches!(redirected.status, 301 | 308)
                && redirected.location.contains(primary_host)
                && redirected.location.contains("/hello")
                && redirected.location.contains("x=1"),
            || format!("status {} location {}", redirected.status, redirected.location),
        );

        env.section("Panel domain move");
        let moved = api
            .post("settings/panel-domain", json!({ "host": "panel.e2e.test", "https": false }))
            .await?;
        env.is("moving the panel domain is accepted", (200..300).contains(&moved.code()), || {
            moved.problem()
        });
        let ask_known = env.anonymous()?.get("tls/ask?domain=primary.e2e.test").await?;
        env.eq("the TLS ask endpoint answers 200 for a known host", &ask_known.code(), &200);
        let ask_panel = env.anonymous()?.get("tls/ask?domain=panel.e2e.test").await?;
        env.eq("the TLS ask endpoint answers 200 for the panel host", &ask_panel.code(), &200);
        let ask_unknown =
            env.anonymous()?.get("tls/ask?domain=not-a-domain.example.invalid").await?;
        env.eq("the TLS ask endpoint answers 404 for an unknown host", &ask_unknown.code(), &404);

        env.section("Remove an old panel address");
        let moved_again = api
            .post("settings/panel-domain", json!({ "host": "panel2.e2e.test", "https": false }))
            .await?;
        env.is(
            "moving the panel domain again is accepted",
            (200..300).contains(&moved_again.code()),
            || moved_again.problem(),
        );
        let removed = api
            .send(
                reqwest::Method::DELETE,
                "settings/panel-domain/panel.e2e.test",
                None,
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.is(
            "removing the old panel address is accepted",
            (200..300).contains(&removed.code()),
            || removed.problem(),
        );
        let ask_gone = env.anonymous()?.get("tls/ask?domain=panel.e2e.test").await?;
        env.eq(
            "the removed address is no longer known to the ask endpoint",
            &ask_gone.code(),
            &404,
        );
        Ok(())
    })
}
