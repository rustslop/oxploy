//! Forward auth (P09.S04, S16, S19): an unauthenticated request to a
//! protected domain redirects to sign in at the auth service; after
//! signing in through the OIDC provider the app answers with the
//! user's headers set. On Caddy the auth service is deployed with an
//! uploaded certificate.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, create_domain_raw, deploy, image_app, self_signed_cert, start_oidc_fake, upload_cert,
};
use crate::Failure;
use crate::env::Env;

struct Answer {
    status: u16,
    location: String,
    body: String,
    cookies: Vec<String>,
}

async fn via_proxy(
    client: &reqwest::Client,
    env: &Env,
    host: &str,
    path: &str,
    cookies: &[String],
) -> Answer {
    let empty =
        Answer { status: 0, location: String::new(), body: String::new(), cookies: Vec::new() };
    let Some(proxy) = env.traefik() else { return empty };
    // On Caddy the auth domain is served over HTTPS with its uploaded
    // certificate: ask it there, by SNI, with certificates unchecked.
    let tls_client;
    let client = if env.proxy() == "caddy" && host == "auth.e2e.test" {
        match (
            env.traefik_secure(),
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .danger_accept_invalid_certs(true)
                .resolve(host, env.traefik_secure().unwrap_or(proxy))
                .build(),
        ) {
            (Some(_), Ok(c)) => {
                tls_client = c;
                &tls_client
            }
            _ => client,
        }
    } else {
        client
    };
    let url = if env.proxy() == "caddy" && host == "auth.e2e.test" {
        format!("https://{host}{path}")
    } else {
        format!("http://{proxy}{path}")
    };
    let mut request = client.get(url).header(reqwest::header::HOST, host);
    if !cookies.is_empty() {
        request = request.header(reqwest::header::COOKIE, cookies.join("; "));
    }
    let Ok(response) = request.send().await else { return empty };
    let status = response.status().as_u16();
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    // The session cookie, as a `name=value` pair for the next request.
    // (reqwest here has no cookie store: the workspace builds it
    // without the cookies feature, so the jar is kept by hand.)
    let cookies: Vec<String> = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .map(|pair| pair.trim().to_owned())
        .collect();
    // Caddy answers a plain-HTTP request for an HTTPS site with a
    // 308 to the same address over HTTPS: follow it there, by SNI.
    if status == 308 && location.starts_with("https://") && env.proxy() == "caddy" {
        if let Ok(tls) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(true)
            .resolve(host, env.traefik_secure().unwrap_or(proxy))
            .build()
        {
            let mut retry = tls.get(&location);
            if !cookies.is_empty() {
                retry = retry.header(reqwest::header::COOKIE, cookies.join("; "));
            }
            if let Ok(second) = retry.send().await {
                let status = second.status().as_u16();
                let location = second
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let cookies: Vec<String> = second
                    .headers()
                    .get_all(reqwest::header::SET_COOKIE)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .filter_map(|v| v.split(';').next())
                    .map(|pair| pair.trim().to_owned())
                    .collect();
                let body = second.text().await.unwrap_or_default();
                return Answer { status, location, body, cookies };
            }
        }
    }
    let body = response.text().await.unwrap_or_default();
    Answer { status, location, body, cookies }
}

fn path_of(location: &str) -> String {
    url::Url::parse(location).map_or_else(
        |_| location.to_owned(),
        |url| {
            let query = url.query().map_or_else(String::new, |q| format!("?{q}"));
            format!("{}{}", url.path(), query)
        },
    )
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("forwardauth").await?;
        let app = image_app(env, &api, &project.id, "authapp", WHOAMI).await?;

        env.section("Fake OIDC provider and auth service");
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

        let auth_domain = "auth.e2e.test";
        let mut deploy_body = json!({
            "auth_domain": auth_domain,
            "base_domain": "e2e.test",
            "provider_id": "fake-idp",
            "https": false,
            "certificate_type": "none",
        });
        if env.proxy() == "caddy" {
            // S16: on Caddy the auth domain is served with an uploaded
            // certificate it names.
            let (chain, key, _fp) = self_signed_cert(env, "auth-cert", auth_domain)?;
            let cert_id =
                upload_cert(&api, &project.organization_id, "auth-cert", &chain, &key).await?;
            deploy_body["certificate_type"] = json!("custom");
            deploy_body["certificate_id"] = json!(cert_id);
            deploy_body["https"] = json!(true);
        }
        let deployed = api.post("servers/local/forward-auth/deploy", deploy_body).await?;
        env.is("the auth service deploys", (200..300).contains(&deployed.code()), || {
            deployed.problem()
        });
        let mut running = false;
        for _ in 0..30 {
            let status = api.get("servers/local/forward-auth").await?;
            if status.body.contains("\"running\"") {
                running = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let auth_logs = env.container_logs("oxploy-forward-auth", 15).await.unwrap_or_default();
        env.is("the auth service container is running", running, || {
            format!("container_status never running; oauth2-proxy logs: {auth_logs}")
        });

        env.section("Deploy the app and protect its domain");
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
                "forward_auth_enabled": true,
            }),
        )
        .await?;
        env.is("the protected domain is accepted", (200..300).contains(&domain.code()), || {
            domain.problem()
        });

        env.section("Sign-in flow");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Failure::new(e.to_string()))?;
        let rendered = {
            let mut text = String::new();
            if let Ok(entries) = std::fs::read_dir(env.data_dir().join("traefik").join("dynamic")) {
                for entry in entries.flatten() {
                    if let Ok(t) = std::fs::read_to_string(entry.path()) {
                        text.push_str(&t);
                    }
                }
            }
            if let Ok(entries) = std::fs::read_dir(env.data_dir().join("caddy").join("sites")) {
                for entry in entries.flatten() {
                    if let Ok(t) = std::fs::read_to_string(entry.path()) {
                        text.push_str(&t);
                    }
                }
            }
            text
        };
        let auth_logs2 = env.container_logs("oxploy-forward-auth", 25).await.unwrap_or_default();
        // The cookie jar, kept by hand (reqwest here has no cookie
        // store): name -> pair, later answers overwrite earlier ones.
        let mut jar: Vec<(String, String)> = Vec::new();
        let mut absorb = |answer: &Answer, jar: &mut Vec<(String, String)>| {
            for pair in &answer.cookies {
                let name = pair.split('=').next().unwrap_or_default().to_owned();
                jar.retain(|(n, _)| n != &name);
                jar.push((name, pair.clone()));
            }
        };
        let jar_pairs = |jar: &Vec<(String, String)>| -> Vec<String> {
            jar.iter().map(|(_, pair)| pair.clone()).collect()
        };
        let mut first = via_proxy(&client, env, &app.host(), "/hello", &[]).await;
        for _ in 0..30 {
            if matches!(first.status, 301 | 302 | 401) && !first.location.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            first = via_proxy(&client, env, &app.host(), "/hello", &[]).await;
        }
        absorb(&first, &mut jar);
        let caddy_logs = env.container_logs("oxploy-caddy", 20).await.unwrap_or_default();
        let caddy_adapt = env
            .exec_in(
                "oxploy-caddy",
                &[],
                &["caddy", "adapt", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
            )
            .await
            .map_or_else(|e| e.message, |r| r.output());
        let app_lines: Vec<String> = rendered
            .lines()
            .filter(|l| l.contains("authapp") || l.contains("reverse_proxy") || l.contains("redir"))
            .map(|l| l.trim().to_owned())
            .collect();
        let adapt_tail: String =
            caddy_adapt.chars().rev().take(700).collect::<String>().chars().rev().collect();
        env.is(
            "an unauthenticated request redirects to sign in",
            matches!(first.status, 301 | 302 | 401)
                && (first.location.contains("oauth2/start")
                    || first.location.contains("/authorize")),
            || format!("lines={app_lines:?} status {} location {}; caddy logs: {caddy_logs}; adapt tail: {adapt_tail}", first.status, first.location,),
        );
        // The auth service either sends the browser to /oauth2/start
        // (Traefik's errors page, Caddy's handle_response) or, for the
        // auth endpoint itself, straight to the provider with a 401
        // and a Location. Either way the next hop is the authorize URL.
        let authorize_url = if first.location.contains("/authorize") {
            first.location.clone()
        } else {
            let start_path = path_of(&first.location);
            let second = via_proxy(&client, env, auth_domain, &start_path, &jar_pairs(&jar)).await;
            absorb(&second, &mut jar);
            env.is(
                "the auth service redirects to the provider",
                matches!(second.status, 301 | 302 | 401) && second.location.contains("/authorize"),
                || format!("status {} location {}", second.status, second.location),
            );
            second.location.clone()
        };
        // Ask the provider's authorize endpoint from inside the proxy
        // container (the issuer address only resolves inside the
        // network, and the published port chain does not reach it
        // from the runner host): wget there prints the redirect, and
        // following it fails on the callback host, which is fine --
        // the Location line of the first answer is what we need.
        let proxy_container =
            if env.proxy() == "caddy" { "oxploy-caddy" } else { "oxploy-traefik" };
        let authorize_out = env
            .exec_in(proxy_container, &[], &["wget", "-S", "-O", "/dev/null", &authorize_url])
            .await
            .map_or_else(|e| e.message, |r| r.output());
        let third_location = authorize_out
            .lines()
            .find_map(|line| {
                let lower = line.to_lowercase();
                lower
                    .strip_prefix("location:")
                    .map(|v| v.trim().to_owned())
                    .or_else(|| line.split_once("Location:").map(|(_, v)| v.trim().to_owned()))
            })
            .unwrap_or_default();
        let third_status = if third_location.is_empty() { 0 } else { 302 };
        env.is(
            "the provider redirects back to the auth service callback",
            third_status == 302 && third_location.contains("/oauth2/callback"),
            || format!("location {third_location} from: {authorize_out}"),
        );
        let callback_path = path_of(&third_location);
        let fourth = via_proxy(&client, env, auth_domain, &callback_path, &jar_pairs(&jar)).await;
        absorb(&fourth, &mut jar);
        env.is(
            "the callback signs in and redirects to the app",
            matches!(fourth.status, 301 | 302),
            || {
                format!(
                    "status {} location {}; auth logs: {auth_logs2}",
                    fourth.status, fourth.location
                )
            },
        );
        let mut fifth = via_proxy(&client, env, &app.host(), "/hello", &jar_pairs(&jar)).await;
        for _ in 0..15 {
            if fifth.status == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            fifth = via_proxy(&client, env, &app.host(), "/hello", &jar_pairs(&jar)).await;
        }
        env.is(
            "after sign-in the app answers with the user header set",
            fifth.status == 200 && fifth.body.contains("e2e@example.com"),
            || {
                format!(
                    "status {} cookies {:?} body {}",
                    fifth.status,
                    jar_pairs(&jar),
                    fifth.body.lines().take(6).collect::<Vec<_>>().join(" | ")
                )
            },
        );
        Ok(())
    })
}
