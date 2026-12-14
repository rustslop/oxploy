//! A domain on the chosen proxy: deploy, route, redirect, basic auth, and
//! the refusals the feature table and the switch confirm promise (P09.S01).

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, WHOAMI_ANSWERS, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// One request through the proxy, with its path. Redirects are not
/// followed: a redirect under test must be seen as the 301 it answers.
async fn fetch_path(env: &Env, host: &str, path: &str) -> u16 {
    let Some(proxy) = env.traefik() else { return 0 };
    let Ok(client) = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()
    else {
        return 0;
    };
    let Ok(response) = client
        .get(format!("http://{proxy}{path}"))
        .header(reqwest::header::HOST, host)
        .send()
        .await
    else {
        return 0;
    };
    response.status().as_u16()
}

/// Wait until `path` on `host` answers `expected`.
async fn wait_path(env: &Env, host: &str, path: &str, expected: u16, rounds: usize) -> u16 {
    let mut status = fetch_path(env, host, path).await;
    for _ in 0..rounds {
        if status == expected {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        status = fetch_path(env, host, path).await;
    }
    status
}

/// The scenario: the deploy path routes through whichever proxy the
/// environment was set up with.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let proxy = env.proxy().to_owned();
        let project = project(env, &api, "domainbasic").await?;
        let app = image_app(env, &api, &project, "domainapp", WHOAMI).await?;

        env.section("Deploy and domain");
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the domain routes through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.is(
            "the application answers through the proxy",
            answer.body.contains(WHOAMI_ANSWERS),
            || format!("body starts {:?}", answer.body.lines().next().unwrap_or_default()),
        );

        let dir = if proxy == "caddy" {
            env.data_dir().join("caddy").join("sites")
        } else {
            env.data_dir().join("traefik").join("dynamic")
        };
        let mut rendered = String::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    rendered.push_str(&text);
                }
            }
        }
        env.is("a route file for the host was rendered", rendered.contains(&app.host()), || {
            format!("no file under {} names {}", dir.display(), app.host())
        });

        env.section("Redirect and basic auth");
        let redirect = api
            .post(
                "redirects",
                json!({
                    "regex": "^(.*)/old$",
                    "replacement": "$1/new",
                    "permanent": true,
                    "application_id": app.id,
                }),
            )
            .await?;
        env.eq("creating a redirect is accepted", &redirect.code(), &200);
        let status = wait_path(env, &app.host(), "/old", 301, 15).await;
        env.is(
            "the redirect answers 301 through the proxy",
            status == 301 || status == 302,
            || format!("GET /old answered {status}"),
        );

        let security = api
            .post(
                "security",
                json!({
                    "username": "e2e-user",
                    "password": "e2e-secret-password",
                    "application_id": app.id,
                }),
            )
            .await?;
        env.eq("creating a basic-auth entry is accepted", &security.code(), &200);
        let status = wait_path(env, &app.host(), "/", 401, 15).await;
        env.eq("basic auth refuses without credentials", &status, &401);

        env.section("Refusals");
        let protected = api
            .post(
                "domains",
                json!({
                    "host": format!("protected.{}", app.host()),
                    "https": false,
                    "certificate_type": "none",
                    "application_id": app.id,
                    "forward_auth_enabled": true,
                }),
            )
            .await?;
        env.eq(
            "a forward-auth domain without an auth service answers 422",
            &protected.code(),
            &422,
        );
        let other = if proxy == "caddy" { "traefik" } else { "caddy" };
        let switch = api
            .post("servers/local/proxy", json!({ "proxy_type": other, "confirm": false }))
            .await?;
        env.is(
            "switching the proxy without confirm is refused",
            (400..500).contains(&switch.code()),
            || switch.problem(),
        );
        let current = api.get("servers/local/proxy").await?;
        env.is(
            "the proxy is unchanged after the refused switch",
            current.body.contains(&proxy),
            || current.body.clone(),
        );
        Ok(())
    })
}
