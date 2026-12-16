//! Access gate (P25.S03, EDG-005/EDG-006): an unauthenticated request
//! is sent to sign in; a signed-in user outside the allow-list gets
//! 403; a forged Cloudflare Access JWT is refused.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, create_domain_raw, deploy, edge_proxy_request, image_app};
use crate::Failure;
use crate::env::Env;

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
