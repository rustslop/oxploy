//! Delivery profiles and asset cache (P25.S04, EDG-007–EDG-009).
//!
//! Switching a domain between direct and connector keeps it serving;
//! the tunnel profile refuses while no tunnel runs; a static asset
//! carries the cache version, a manual purge bumps it and a deploy
//! purges again.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, create_domain_raw, deploy, domain_id_of, edge_proxy_request, image_app,
};
use crate::Failure;
use crate::env::Env;

async fn cache_version(env: &Env, api: &crate::api::ApiClient, project_id: &str) -> u64 {
    let _ = env;
    api.get(&format!("projects/{project_id}/edge-settings"))
        .await
        .ok()
        .and_then(|answer| answer.decode::<serde_json::Value>().ok())
        .and_then(|value| value.get("cache_version").and_then(|v| v.as_u64()))
        .unwrap_or(0)
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("delivery").await?;
        let app = image_app(env, &api, &project.id, "deliveryapp", WHOAMI).await?;
        env.section("Deploy the app and give it a domain");
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let domain = create_domain_raw(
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
        env.is("the domain is accepted", (200..300).contains(&domain.code()), || domain.problem());
        let domain_id = domain_id_of(&domain)?;

        env.section("Delivery profiles are stored and checked");
        let direct = api.get(&format!("domains/{domain_id}/delivery")).await?;
        env.is("the default profile is direct", direct.body.contains("\"direct\""), || {
            direct.problem()
        });
        let tunnel =
            api.put(&format!("domains/{domain_id}/delivery"), json!({"profile": "tunnel"})).await?;
        env.eq("the tunnel profile refuses while no tunnel runs", &tunnel.code(), &422);
        let connector = api
            .put(
                &format!("domains/{domain_id}/delivery"),
                json!({
                    "profile": "connector",
                    "connector": "custom",
                    "upstream": "http://127.0.0.1:9",
                }),
            )
            .await?;
        env.is(
            "the connector profile is stored with its check",
            (200..300).contains(&connector.code()) && connector.body.contains("\"connector\""),
            || connector.problem(),
        );
        let back =
            api.put(&format!("domains/{domain_id}/delivery"), json!({"profile": "direct"})).await?;
        env.is("switching back to direct is stored", (200..300).contains(&back.code()), || {
            back.problem()
        });
        let mut served_status = 0u16;
        for _ in 0..15 {
            let served =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            served_status = served.status;
            if served_status == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.eq("the domain keeps serving after the switches", &served_status, &200);

        env.section("Asset cache: version signal, manual purge, deploy purge");
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"cache_enabled": true, "cache_ttl_secs": 60}),
            )
            .await?;
        env.is("the cache is on", (200..300).contains(&settings.code()), || settings.problem());
        let before = cache_version(env, &api, &project.id).await;
        let mut first: Option<(String, String)> = None;
        let mut last = String::from("no answer");
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            last = format!(
                "status {} cache {:?} location {:?} body {}",
                answer.status,
                answer.cache,
                answer.location,
                answer.body.chars().take(160).collect::<String>()
            );
            if answer.status == 200
                && answer.body.to_ascii_lowercase().contains("x-oxploy-cache-version")
            {
                first = Some((answer.body, answer.cache));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        match first {
            Some((body, cache)) => {
                env.pass("a static asset carries the cache version to the app");
                let traefik_logs = if cache == "MISS" {
                    String::new()
                } else {
                    env.container_logs("traefik", 120).await.unwrap_or_default()
                };
                env.is("the first static asset is a cache miss", cache == "MISS", || {
                    format!("cache header was {cache:?}; traefik log: {traefik_logs}")
                });
                let second =
                    edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                        .await?;
                env.eq("the second static asset answers 200", &second.status, &200);
                env.eq(
                    "the second static asset is served from the cache",
                    &second.cache,
                    &"HIT".to_owned(),
                );
                env.eq("the cached answer is the stored body", &second.body, &body);
            }
            None => {
                env.is("a static asset carries the cache version to the app", false, || {
                    format!("want the whoami echo to show X-Oxploy-Cache-Version; last: {last}")
                });
                env.is("the first static asset is a cache miss", false, || {
                    "no proxy answer carried the cache version".to_owned()
                });
                env.is("the second static asset is served from the cache", false, || {
                    "no proxy answer carried the cache version".to_owned()
                });
                env.is("the cached answer is the stored body", false, || {
                    "no proxy answer carried the cache version".to_owned()
                });
            }
        }
        let purge =
            api.post(&format!("projects/{}/edge-cache/purge", project.id), json!({})).await?;
        env.is("the manual purge answers", (200..300).contains(&purge.code()), || purge.problem());
        let after_purge = cache_version(env, &api, &project.id).await;
        env.is("the purge bumps the version", after_purge == before + 1, || {
            format!("before {before}, after {after_purge}")
        });
        let mut refetched = false;
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "MISS" {
                refetched = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the asset is fetched again after the purge", refetched, || {
            "want a MISS after the version bump".to_owned()
        });
        let status = deploy(env, &api, &app).await?;
        env.eq("the app redeploys", status.as_str(), "done");
        let mut after_deploy = after_purge;
        for _ in 0..15 {
            after_deploy = cache_version(env, &api, &project.id).await;
            if after_deploy > after_purge {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the deploy purges the cache again", after_deploy > after_purge, || {
            format!("after purge {after_purge}, after deploy {after_deploy}")
        });
        let mut refetched = false;
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "MISS" {
                refetched = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the deployed asset is fetched again after the deploy", refetched, || {
            "want a MISS after the deploy's version bump".to_owned()
        });
        Ok(())
    })
}
