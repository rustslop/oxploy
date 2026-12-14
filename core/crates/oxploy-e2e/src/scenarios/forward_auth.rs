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
    let mut request =
        client.get(format!("http://{proxy}{path}")).header(reqwest::header::HOST, host);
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
    let cookies = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .map(|pair| pair.trim().to_owned())
        .collect();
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
        let (issuer, published) = start_oidc_fake(env).await?;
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
        let traefik_logs = env.container_logs("oxploy-traefik", 25).await.unwrap_or_default();
        let auth_logs2 = env.container_logs("oxploy-forward-auth", 25).await.unwrap_or_default();
        let discovery_url = format!("{issuer}/.well-known/openid-configuration");
        let from_traefik = env
            .exec_in("oxploy-traefik", &[], &["wget", "-qO-", "-T", "5", &discovery_url])
            .await
            .map_or_else(|e| e.message, |r| format!("exit {:?}: {}", r.exit_code, r.output()));
        let from_oidc = env
            .exec_in(
                "oidcfake",
                &[],
                &[
                    "wget",
                    "-qO-",
                    "-T",
                    "5",
                    "http://127.0.0.1:8080/.well-known/openid-configuration",
                ],
            )
            .await
            .map_or_else(|e| e.message, |r| format!("exit {:?}: {}", r.exit_code, r.output()));
        let overview = api
            .get("servers/local/proxy/overview")
            .await
            .map_or_else(|e| e.to_string(), |r| r.body.clone());
        let mut first = via_proxy(&client, env, &app.host(), "/hello", &[]).await;
        for _ in 0..30 {
            if matches!(first.status, 301 | 302) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            first = via_proxy(&client, env, &app.host(), "/hello", &[]).await;
        }
        env.is(
            "an unauthenticated request redirects to sign in",
            matches!(first.status, 301 | 302) && first.location.contains("oauth2/start"),
            || {
                format!(
                    "status {} location {}; rendered {} has host={} forwardAuth={}: {}; traefik logs: {traefik_logs}; auth logs: {auth_logs2}; discovery via traefik: {from_traefik}; inside oidc: {from_oidc}; overview: {overview}",
                    first.status,
                    first.location,
                    rendered.len(),
                    rendered.contains(&app.host()),
                    rendered.contains("forwardAuth") || rendered.contains("forward_auth"),
                    rendered.replace('\n', " | "),
                )
            },
        );
        let start_path = path_of(&first.location);
        let auth_host = if env.proxy() == "caddy" {
            // The auth domain is served over HTTPS on Caddy here; the
            // sign-in start is still asked through the proxy by host.
            auth_domain
        } else {
            auth_domain
        };
        let _ = auth_host;
        let second = via_proxy(&client, env, auth_domain, &start_path, &[]).await;
        env.is(
            "the auth service redirects to the provider",
            matches!(second.status, 301 | 302) && second.location.contains("/authorize"),
            || format!("status {} location {}", second.status, second.location),
        );
        // Ask the provider's authorize endpoint at its published
        // address (the issuer name only resolves inside the network).
        let mut authorize = url::Url::parse(&second.location)
            .map_err(|e| Failure::new(format!("authorize url: {e}")))?;
        let _ = authorize.set_host(Some("127.0.0.1"));
        let _ = authorize.set_port(Some(published.port()));
        let third = client.get(authorize.to_string()).send().await;
        let (third_status, third_location) = match third {
            Ok(r) => (
                r.status().as_u16(),
                r.headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned(),
            ),
            Err(e) => (0, e.to_string()),
        };
        env.is(
            "the provider redirects back to the auth service callback",
            matches!(third_status, 301 | 302) && third_location.contains("/oauth2/callback"),
            || format!("status {third_status} location {third_location}"),
        );
        let callback_path = path_of(&third_location);
        let fourth = via_proxy(&client, env, auth_domain, &callback_path, &[]).await;
        let session_cookies = fourth.cookies.clone();
        env.is(
            "the callback signs in and redirects to the app",
            matches!(fourth.status, 301 | 302),
            || format!("status {} location {}", fourth.status, fourth.location),
        );
        let mut fifth = via_proxy(&client, env, &app.host(), "/hello", &session_cookies).await;
        for _ in 0..15 {
            if fifth.status == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            fifth = via_proxy(&client, env, &app.host(), "/hello", &session_cookies).await;
        }
        env.is(
            "after sign-in the app answers with the user header set",
            fifth.status == 200 && fifth.body.contains("e2e@example.com"),
            || {
                format!(
                    "status {} body {}",
                    fifth.status,
                    fifth.body.lines().take(6).collect::<Vec<_>>().join(" | ")
                )
            },
        );
        Ok(())
    })
}
