//! Access gate (P25.S03, EDG-005/EDG-006): an unauthenticated request
//! is sent to sign in; a signed-in user outside the allow-list gets
//! 403; a forged Cloudflare Access JWT is refused.

use std::fmt::Write as _;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, create_domain_raw, deploy, edge_proxy_request, image_app};
use crate::Failure;
use crate::env::Env;

/// Percent-encode a query value for the panel gate redirect.
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("accessgate").await?;
        let app = image_app(env, &api, &project.id, "gateapp", WHOAMI).await?;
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

        env.section("Panel gate: anonymous visitors go to sign in");
        let gate = api
            .put(
                &format!("applications/{}/access-gate", app.id),
                json!({
                    "enabled": true,
                    "mode": "panel",
                    "allow_emails": ["nobody@e2e.test"],
                    "allow_groups": [],
                }),
            )
            .await?;
        env.is("the gate is stored", (200..300).contains(&gate.code()), || gate.problem());
        let mut anon = None;
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
            anon = Some(answer.status);
            if anon == Some(401) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.eq("an unauthenticated request is sent to sign in (401)", &anon.unwrap_or(0), &401);

        env.section("A user outside the allow-list gets 403; inside, the app answers");
        let session = api.cookie_header().unwrap_or_default();
        let outside = edge_proxy_request(
            env,
            "GET",
            &app.host(),
            "/hello",
            &[],
            std::slice::from_ref(&session),
            None,
        )
        .await?;
        env.eq("the admin (not listed) gets 403", &outside.status, &403);
        let gate = api
            .put(
                &format!("applications/{}/access-gate", app.id),
                json!({
                    "enabled": true,
                    "mode": "panel",
                    "allow_emails": ["admin@example.com"],
                    "allow_groups": [],
                }),
            )
            .await?;
        env.is("the gate now lists the admin", (200..300).contains(&gate.code()), || {
            gate.problem()
        });
        let mut inside = 0;
        for _ in 0..10 {
            let answer = edge_proxy_request(
                env,
                "GET",
                &app.host(),
                "/hello",
                &[],
                std::slice::from_ref(&session),
                None,
            )
            .await?;
            inside = answer.status;
            if inside == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.eq("the listed admin reaches the app", &inside, &200);

        env.section("Panel gate: full return trip (entry -> gate-return -> handoff)");
        let rd = format!("http://{}/hello", app.host());
        let entry = edge_proxy_request(
            env,
            "GET",
            &app.host(),
            &format!("/.oxploy/api/v1/edge/entry?rd={}", enc(&rd)),
            &[],
            &[],
            None,
        )
        .await?;
        env.is(
            "entry redirects to panel login carrying gate-return",
            (entry.status == 302 || entry.status == 303)
                && entry.location.contains("gate-return")
                && entry.location.contains("next="),
            || format!("status {} location {}", entry.status, entry.location),
        );

        // Simulate the browser: after panel login the session cookie exists on
        // the panel origin, so gate-return mints a handoff token for the app.
        let session = api.cookie_header().unwrap_or_default();
        let gate_return_path =
            format!("/api/v1/edge/gate-return?rd={}&app={}", enc(&rd), enc(&app.id));
        let panel_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Failure::new(e.to_string()))?;
        let returned = panel_client
            .get(format!("{}{}", env.url().trim_end_matches('/'), gate_return_path))
            .header(reqwest::header::COOKIE, session.as_str())
            .send()
            .await
            .map_err(|e| Failure::new(format!("gate-return request failed: {e}")))?;
        let returned_status = returned.status().as_u16();
        let returned_loc = returned
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        env.is(
            "gate-return redirects to the app-host handoff",
            (returned_status == 302 || returned_status == 303)
                && returned_loc.contains("/.oxploy/api/v1/edge/gate-handoff?token="),
            || format!("status {returned_status} location {returned_loc}"),
        );

        // Follow the handoff on the app host through the proxy: plants gate cookie.
        let handoff_path = returned_loc
            .split_once("://")
            .and_then(|(_, rest)| rest.split_once('/').map(|(_, p)| format!("/{p}")))
            .unwrap_or_default();
        let handoff =
            edge_proxy_request(env, "GET", &app.host(), &handoff_path, &[], &[], None).await?;
        env.is(
            "gate-handoff redirects to the app and sets the gate cookie",
            (handoff.status == 302 || handoff.status == 303)
                && handoff.location.contains("/hello")
                && handoff.set_cookies.iter().any(|c| c.starts_with("oxploy_edge_gate=")),
            || {
                format!(
                    "status {} location {} cookies {:?}",
                    handoff.status, handoff.location, handoff.set_cookies
                )
            },
        );
        let gate_cookie: Vec<String> = handoff
            .set_cookies
            .iter()
            .filter(|c| c.starts_with("oxploy_edge_gate="))
            .cloned()
            .collect();
        let reached =
            edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &gate_cookie, None).await?;
        env.eq("the gate cookie grants access to the app", &reached.status, &200);

        env.section("Cloudflare Access gate: a forged JWT is refused");
        let gate = api
            .put(
                &format!("applications/{}/access-gate", app.id),
                json!({
                    "enabled": true,
                    "mode": "cloudflare_access",
                    "team_domain": "team.cloudflareaccess.com",
                    "audience": "e2e-audience",
                    "allow_emails": [],
                    "allow_groups": [],
                }),
            )
            .await?;
        env.is("the Cloudflare gate is stored", (200..300).contains(&gate.code()), || {
            gate.problem()
        });
        let forged_headers = [(
            "Cf-Access-Jwt-Assertion".to_owned(),
            "eyJhbGciOiJSUzI1NiIsImtpZCI6ImZvcmdlZCJ9.eyJlbWFpbCI6ImFkYUBleGFtcGxlLmNvbSIsImF1ZCI6ImUyZS1hdWRpZW5jZSJ9.forgedsignature".to_owned(),
        )];
        let mut forged_status = 0;
        for _ in 0..10 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &forged_headers, &[], None)
                    .await?;
            forged_status = answer.status;
            if forged_status == 403 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.eq("a forged Access JWT is refused (403)", &forged_status, &403);
        let no_token =
            edge_proxy_request(env, "GET", &app.host(), "/hello", &[], &[], None).await?;
        env.eq("no Access token is sent to sign in (401)", &no_token.status, &401);
        Ok(())
    })
}
