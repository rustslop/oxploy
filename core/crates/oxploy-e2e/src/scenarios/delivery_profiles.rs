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

        env.section(
            "Asset cache: real proxy-level cached hit, purge, deploy purge, bypass, no leakage",
        );
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"cache_enabled": true, "cache_ttl_secs": 60}),
            )
            .await?;
        env.is("the cache is on", (200..300).contains(&settings.code()), || settings.problem());
        // Redeploy so proxy routes (including the cache router) are definitely synced.
        let status = deploy(env, &api, &app).await?;
        env.eq("app redeploys for cache routing", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let before = cache_version(env, &api, &project.id).await;

        // First request: MISS (origin fetched) and body stored.
        let mut first = None;
        let mut last_first = String::new();
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            last_first = format!(
                "status={} cache={} body={}",
                answer.status,
                answer.cache,
                answer.body.chars().take(200).collect::<String>()
            );
            if answer.status == 200 && answer.cache == "MISS" {
                first = Some(answer);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let first = first.ok_or_else(|| {
            Failure::new(format!(
                "first static asset request was not a cache MISS (last: {last_first})"
            ))
        })?;
        env.eq("first static asset is a MISS", first.cache.as_str(), "MISS");

        // Second request: HIT served from cache (no origin fetch).
        let mut hit = None;
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "HIT" {
                hit = Some(answer);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let hit =
            hit.ok_or_else(|| Failure::new("second static asset request was not a cache HIT"))?;
        env.is("cached asset is served from cache (HIT)", hit.cache == "HIT", || hit.cache.clone());
        env.is("cached body matches origin body", hit.body == first.body, || {
            "cache body differed from origin".to_owned()
        });

        // Manual purge bumps version and forces a fresh origin fetch.
        let purge =
            api.post(&format!("projects/{}/edge-cache/purge", project.id), json!({})).await?;
        env.is("the manual purge answers", (200..300).contains(&purge.code()), || purge.problem());
        let after_purge = cache_version(env, &api, &project.id).await;
        env.is("the purge bumps the version", after_purge == before + 1, || {
            format!("before {before}, after {after_purge}")
        });
        let mut after_purge_miss = false;
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "MISS" {
                after_purge_miss = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        env.is("purge forces a fresh origin fetch (MISS)", after_purge_miss, || {
            "expected MISS after purge".to_owned()
        });

        // Deploy purges the cache again (version bump) and next request is MISS.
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
        let mut after_deploy_miss = false;
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "MISS" {
                after_deploy_miss = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        env.is("deploy forces a fresh origin fetch (MISS)", after_deploy_miss, || {
            "expected MISS after deploy".to_owned()
        });

        // Cache off bypasses.
        let off = api
            .put(&format!("projects/{}/edge-settings", project.id), json!({"cache_enabled": false}))
            .await?;
        env.is("cache is turned off", (200..300).contains(&off.code()), || off.problem());
        let mut bypassed = false;
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache != "HIT" {
                bypassed = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        env.is("cache off bypasses the cache", bypassed, || {
            "expected non-HIT when cache off".to_owned()
        });

        // No cross-project leakage: a different project's cached asset is not served.
        let project2 = api.create_project("delivery2").await?;
        let app2 = image_app(env, &api, &project2.id, "deliveryapp2", WHOAMI).await?;
        let status2 = deploy(env, &api, &app2).await?;
        env.eq("second app deploys", status2.as_str(), "done");
        let _ = env.wait_service(&app2.service(), "1/1", 30).await?;
        let domain2 = create_domain_raw(
            &api,
            json!({
                "host": app2.host(),
                "https": false,
                "port": 80,
                "certificate_type": "none",
                "application_id": app2.id,
            }),
        )
        .await?;
        env.is("second domain is accepted", (200..300).contains(&domain2.code()), || {
            domain2.problem()
        });
        let settings2 = api
            .put(
                &format!("projects/{}/edge-settings", project2.id),
                json!({"cache_enabled": true, "cache_ttl_secs": 60}),
            )
            .await?;
        env.is("second cache is on", (200..300).contains(&settings2.code()), || {
            settings2.problem()
        });
        let mut other_miss = false;
        for _ in 0..20 {
            let answer =
                edge_proxy_request(env, "GET", &app2.host(), "/static/app.js", &[], &[], None)
                    .await?;
            if answer.status == 200 && answer.cache == "MISS" {
                other_miss = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("other project gets its own MISS (no cross-project cache leak)", other_miss, || {
            "expected MISS for second project".to_owned()
        });
        Ok(())
    })
}
