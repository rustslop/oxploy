//! Per-app routing options (P09.S03): force HTTPS answers a 301 to
//! everywhere over HTTPS, the www redirect sends one variant to the
//!
//! other with path and query kept, gzip answers `Content-Encoding:
//! gzip`, and a request under an added prefix reaches the app under it.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, create_domain_raw, deploy, http_get, https_get, https_get_padded, image_app,
    self_signed_cert, upload_cert, wait_https,
};
use crate::Failure;
use crate::env::Env;

async fn patch_options(
    env: &mut Env,
    api: &crate::api::ApiClient,
    app: &str,
    body: serde_json::Value,
) {
    match api.patch(&format!("applications/{app}"), body).await {
        Ok(answer) => {
            env.is("the routing options are accepted", (200..300).contains(&answer.code()), || {
                answer.problem()
            });
        }
        Err(error) => env.fail("the routing options are accepted", error.to_string()),
    }
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("routingopts").await?;
        let app = image_app(env, &api, &project.id, "routeapp", WHOAMI).await?;
        let host = app.host();

        env.section("HTTPS domain");
        let (chain, key, _fp) = self_signed_cert(env, "route-cert", &host)?;
        let cert_id =
            upload_cert(&api, &project.organization_id, "route-cert", &chain, &key).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        for h in [host.clone(), format!("www.{host}")] {
            let domain = create_domain_raw(
                &api,
                json!({
                    "host": h,
                    "https": true,
                    "port": 80,
                    "certificate_type": "custom",
                    "certificate_id": cert_id,
                    "application_id": app.id,
                }),
            )
            .await?;
            env.is(
                "a custom-certificate domain is accepted",
                (200..300).contains(&domain.code()),
                || domain.problem(),
            );
        }
        env.eq("the app answers over HTTPS", &wait_https(env, &host, "/", 200, 15).await, &200);

        env.section("Force HTTPS");
        patch_options(env, &api, &app.id, json!({ "force_https": true })).await;
        let mut answer = http_get(env, &host, "/hello?x=1").await;
        for _ in 0..15 {
            if answer.status == 301 || answer.status == 308 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            answer = http_get(env, &host, "/hello?x=1").await;
        }
        env.is(
            "plain HTTP answers a permanent redirect to HTTPS",
            matches!(answer.status, 301 | 308),
            || format!("status {} location {}", answer.status, answer.location),
        );
        env.is(
            "the redirect keeps host, path and query",
            answer.location.contains(&format!("https://{host}/hello")),
            || answer.location.clone(),
        );
        patch_options(env, &api, &app.id, json!({ "force_https": false })).await;

        env.section("Gzip");
        patch_options(env, &api, &app.id, json!({ "gzip": true })).await;
        // A padded request header makes whoami's answer well over any
        // size a compress middleware skips small bodies at.
        let mut gz = https_get_padded(env, &host).await;
        for _ in 0..15 {
            if gz.encoding.to_lowercase().contains("gzip") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            gz = https_get_padded(env, &host).await;
        }
        env.is(
            "a gzip-accepting request gets Content-Encoding: gzip",
            gz.encoding.to_lowercase().contains("gzip"),
            || format!("status {} encoding '{}'", gz.status, gz.encoding),
        );
        patch_options(env, &api, &app.id, json!({ "gzip": false })).await;

        env.section("www redirect");
        patch_options(env, &api, &app.id, json!({ "www_redirect": "non_www" })).await;
        let mut www = https_get(env, &format!("www.{host}"), "/hello?x=1", false).await;
        for _ in 0..15 {
            if matches!(www.status, 301 | 308) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            www = https_get(env, &format!("www.{host}"), "/hello?x=1", false).await;
        }
        env.is(
            "www redirects to the bare host",
            matches!(www.status, 301 | 308)
                && www.location.contains(&format!("https://{host}/hello")),
            || format!("status {} location {}", www.status, www.location),
        );
        patch_options(env, &api, &app.id, json!({ "www_redirect": "none" })).await;

        env.section("Added prefix");
        patch_options(env, &api, &app.id, json!({ "add_path_prefix": "/pfx" })).await;
        let mut prefixed = https_get(env, &host, "/hello", false).await;
        for _ in 0..15 {
            if prefixed.body.contains("/pfx/hello") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            prefixed = https_get(env, &host, "/hello", false).await;
        }
        env.is(
            "a request under an added prefix reaches the app under it",
            prefixed.body.contains("/pfx/hello"),
            || prefixed.body.lines().take(4).collect::<Vec<_>>().join(" | "),
        );
        Ok(())
    })
}
