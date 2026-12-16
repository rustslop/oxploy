//! Attack mode (P25.S02, EDG-003).
//!
//! With attack mode on, a visitor who does not solve the proof-of-work
//! challenge never reaches the app; a browser-like client that solves
//! it does; a replayed clearance from another visitor fails.

use futures_util::future::BoxFuture;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::steps::{WHOAMI, create_domain_raw, deploy, edge_proxy_request, image_app};
use crate::Failure;
use crate::env::Env;

fn leading_zero_bits(hash: &[u8]) -> u32 {
    let mut bits = 0u32;
    for byte in hash {
        bits += byte.leading_zeros();
        if *byte != 0 {
            break;
        }
    }
    bits
}

fn grind(token: &str, difficulty: u8) -> u64 {
    let mut solution = 0u64;
    loop {
        let mut hasher = Sha256::new();
        hasher.update(format!("{token}:{solution}").as_bytes());
        if leading_zero_bits(&hasher.finalize()) >= u32::from(difficulty) {
            return solution;
        }
        solution += 1;
    }
}

fn token_of(page: &str) -> Option<(String, u8)> {
    let start = page.find("const token = \"")? + "const token = \"".len();
    let end = page[start..].find('"')? + start;
    let token = page[start..end].to_owned();
    let dstart = page.find("const difficulty = ")? + "const difficulty = ".len();
    let difficulty: u8 = page[dstart..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()?;
    Some((token, difficulty))
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("attackmode").await?;
        let app = image_app(env, &api, &project.id, "shieldapp", WHOAMI).await?;
        env.section("Deploy the app, give it a domain, turn attack mode on");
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
        let settings = api
            .put(
                &format!("projects/{}/edge-settings", project.id),
                json!({"attack_mode_enabled": true, "attack_difficulty": 10}),
            )
            .await?;
        env.is("attack mode is on", (200..300).contains(&settings.code()), || settings.problem());

        env.section("A client that does not solve it never reaches the app");
        let ua = [("User-Agent".to_owned(), "e2e-browser".to_owned())];
        let mut challenged = None;
        for _ in 0..15 {
            let answer =
                edge_proxy_request(env, "GET", &app.host(), "/hello", &ua, &[], None).await?;
            if answer.status == 401 {
                challenged = Some(answer);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let Some(challenge) = challenged else {
            return Err(Failure::new("want a 401 challenge page through the proxy"));
        };
        // A proxy may discard a forward-auth error body: the entry the
        // 401 names is where the page reliably is, so follow it there.
        let page_body = if token_of(&challenge.body).is_some() || challenge.location.is_empty() {
            challenge.body.clone()
        } else {
            let path = challenge.location.split_once("://").map_or_else(
                || challenge.location.clone(),
                |(_, rest)| {
                    rest.split_once('/').map_or_else(|| "/".to_owned(), |(_, p)| format!("/{p}"))
                },
            );
            edge_proxy_request(env, "GET", &app.host(), &path, &ua, &[], None).await?.body
        };
        env.is("the challenge page carries a token", token_of(&page_body).is_some(), || {
            page_body.chars().take(300).collect::<String>()
        });
        let Some((token, difficulty)) = token_of(&page_body) else {
            return Err(Failure::new("the challenge page carries no token"));
        };

        env.section("Solving it earns clearance");
        let solution = grind(&token, difficulty);
        let rd = format!("http://{}/hello", app.host());
        let solved = edge_proxy_request(
            env,
            "POST",
            &app.host(),
            "/.oxploy/api/v1/edge/challenge/solve",
            &ua,
            &[],
            Some(json!({"token": token, "solution": solution, "rd": rd}).to_string()),
        )
        .await?;
        env.is(
            "the solve is accepted",
            solved.status == 200 && solved.body.contains("\"ok\":true")
                || solved.body.contains("\"ok\": true"),
            || format!("status {} body {}", solved.status, solved.body),
        );
        let clearance: Vec<String> = solved
            .set_cookies
            .iter()
            .filter(|c| c.starts_with("oxploy_edge_clearance="))
            .cloned()
            .collect();
        env.is("a clearance cookie is set", !clearance.is_empty(), || {
            "want Set-Cookie clearance".to_owned()
        });

        env.section("The cleared visitor reaches the app; another visitor does not");
        let reached =
            edge_proxy_request(env, "GET", &app.host(), "/hello", &ua, &clearance, None).await?;
        env.eq("the app answers the cleared visitor", &reached.status, &200);
        let other_ua = [("User-Agent".to_owned(), "e2e-other-visitor".to_owned())];
        let replayed =
            edge_proxy_request(env, "GET", &app.host(), "/hello", &other_ua, &clearance, None)
                .await?;
        env.eq("a replayed clearance from another visitor is challenged", &replayed.status, &401);
        Ok(())
    })
}
