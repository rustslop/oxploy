//! Proxy switch routes (P09.S31): with a running preview and the auth
//! service deployed on Traefik, switching the server's proxy to Caddy
//! removes their Traefik files, writes their Caddy sites, and both
//! answer through the new proxy with no reconcile.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, image_app, project, start_oidc_fake};
use crate::Failure;
use crate::env::Env;

async fn preview_status(api: &crate::api::ApiClient, id: &str) -> String {
    let Ok(answer) = api.get(&format!("preview-deployments/{id}")).await else {
        return String::new();
    };
    answer
        .decode::<serde_json::Value>()
        .map_or_else(|_| String::new(), |v| v["status"].as_str().unwrap_or_default().to_owned())
}

/// The scenario (Traefik environments only: it switches to Caddy).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let proxy = env.proxy().to_owned();
        env.eq("the environment runs Traefik", proxy.as_str(), "traefik");
        let project = project(env, &api, "switchroutes").await?;
        let app = image_app(env, &api, &project, "switchapp", WHOAMI).await?;

        env.section("A running preview");
        let enabled = api
            .patch_application_raw(&app.id, json!({ "is_preview_deployments_active": true }))
            .await?;
        env.eq("preview deployments are enabled", &enabled.code(), &200);
        let queued = api
            .post(
                &format!("applications/{}/preview-deploy", app.id),
                json!({
                    "branch": "feature-x",
                    "commit_sha": "0123456789abcdef0123456789abcdef01234567",
                    "pull_request_number": 7,
                    "pull_request_url": "https://example.invalid/pull/7"
                }),
            )
            .await?;
        env.is("the preview deploy is accepted", (200..300).contains(&queued.code()), || {
            queued.problem()
        });
        let body: serde_json::Value = queued.decode().unwrap_or_default();
        let preview_id = body["preview_id"].as_str().unwrap_or_default().to_owned();
        let subdomain = body["subdomain"].as_str().unwrap_or_default().to_owned();
        let address = body
            .get("addresses")
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        let preview_host = url::Url::parse(&address)
            .ok()
            .and_then(|u| u.host_str().map(ToOwned::to_owned))
            .unwrap_or_default();
        let running = env
            .wait_for(60, Duration::from_secs(2), || async {
                !preview_id.is_empty() && preview_status(&api, &preview_id).await == "running"
            })
            .await;
        env.is("the preview is running", running, || {
            format!("preview {preview_id} at {subdomain}")
        });
        if running && !preview_host.is_empty() {
            env.eq(
                "the preview answers through Traefik",
                &env.wait_route(&preview_host, 200, 15).await,
                &200,
            );
        }

        env.section("The auth service");
        let (issuer, _published) = start_oidc_fake(env).await?;
        let provider = api
            .post(
                "sso/providers",
                json!({
                    "provider_id": "fake-idp",
                    "issuer": issuer,
                    "domain": "example.com",
                    "oidc": {
                        "client_id": "e2e-client",
                        "client_secret": "e2e-secret",
                        "authorization_url": format!("{issuer}/authorize"),
                        "token_url": format!("{issuer}/token"),
                        "userinfo_url": format!("{issuer}/userinfo"),
                        "scopes": "openid email profile",
                    },
                }),
            )
            .await?;
        env.is("the SSO provider is created", (200..300).contains(&provider.code()), || {
            provider.problem()
        });
        let deployed = api
            .post(
                "servers/local/forward-auth/deploy",
                json!({
                    "auth_domain": "auth.e2e.test",
                    "base_domain": "e2e.test",
                    "provider_id": "fake-idp",
                    "https": false,
                    "certificate_type": "none",
                }),
            )
            .await?;
        env.is("the auth service deploys", (200..300).contains(&deployed.code()), || {
            deployed.problem()
        });

        env.section("Switch the proxy to Caddy");
        let switched = api
            .post("servers/local/proxy", json!({ "proxy_type": "caddy", "confirm": true }))
            .await?;
        env.is("the switch is accepted", (200..300).contains(&switched.code()), || {
            switched.problem()
        });
        env.is(
            "the switch answer lists the preview and the auth service without error",
            switched.body.contains("preview") && !switched.body.contains("\"error\": \""),
            || switched.body.clone(),
        );

        env.section("Files follow the switch");
        let dyn_dir = env.data_dir().join("traefik").join("dynamic");
        let sites_dir = env.data_dir().join("caddy").join("sites");
        let has = |dir: &std::path::Path, needle: &str| -> bool {
            std::fs::read_dir(dir).ok().is_some_and(|entries| {
                entries
                    .flatten()
                    .any(|e| e.file_name().to_string_lossy().to_lowercase().contains(needle))
            })
        };
        env.is("no Traefik forward-auth file is left", !has(&dyn_dir, "forward-auth"), || {
            "still there".to_owned()
        });
        env.is("the Caddy forward-auth site exists", has(&sites_dir, "forward-auth"), || {
            "missing".to_owned()
        });
        env.is(
            "no Traefik preview file is left",
            !has(&dyn_dir, &subdomain.to_lowercase()),
            || "still there".to_owned(),
        );
        env.is("the Caddy preview site exists", has(&sites_dir, &subdomain.to_lowercase()), || {
            "missing".to_owned()
        });

        env.section("Both answer through Caddy, no reconcile");
        if !preview_host.is_empty() {
            env.eq(
                "the preview answers through Caddy after the switch",
                &env.wait_route(&preview_host, 200, 15).await,
                &200,
            );
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Failure::new(e.to_string()))?;
        let Some(proxy_addr) = env.traefik() else {
            return Err(Failure::new("the proxy published no port"));
        };
        let mut status = 0u16;
        let mut location = String::new();
        for _ in 0..15 {
            match client
                .get(format!("http://{proxy_addr}/oauth2/start?rd=http://app.e2e.test/"))
                .header(reqwest::header::HOST, "auth.e2e.test")
                .send()
                .await
            {
                Ok(r) => {
                    status = r.status().as_u16();
                    location = r
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_owned();
                }
                Err(e) => {
                    status = 0;
                    location = e.to_string();
                }
            }
            if matches!(status, 301 | 302) && location.contains("/authorize") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let auth_site = std::fs::read_to_string(
            env.data_dir().join("caddy").join("sites").join("oxploy-forward-auth.caddy"),
        )
        .unwrap_or_default();
        let caddy_logs = env.container_logs("oxploy-caddy", 20).await.unwrap_or_default();
        let caddy_adapt = env
            .exec_in(
                "oxploy-caddy",
                &[],
                &["caddy", "adapt", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
            )
            .await
            .map_or_else(|e| e.message, |r| r.output());
        let auth_logs = env.container_logs("oxploy-forward-auth", 15).await.unwrap_or_default();
        env.is(
            "the auth domain answers at the auth service through Caddy",
            matches!(status, 301 | 302) && location.contains("/authorize"),
            || format!(
                "status {status} location {location}; auth site: {auth_site}; caddy logs: {caddy_logs}; adapt: {caddy_adapt}; auth logs: {auth_logs}"
            ),
        );
        Ok(())
    })
}
