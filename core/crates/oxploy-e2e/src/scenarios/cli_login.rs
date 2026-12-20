//! CLI login through the browser (IAM-036): a device request starts, polls
//! as pending, is approved by the signed-in session, and hands its key over
//! exactly once; the key then authenticates API calls.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::accepted;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

/// Poll once, backing off on the auth rate limiter (429): the CLI polls on
/// its own interval; three polls in one second here trip the governor.
async fn poll_cli(api: &ApiClient, device_code: &str) -> Result<crate::api::Response, Failure> {
    for _ in 0..15 {
        let response = api.post("auth/cli/poll", json!({ "device_code": device_code })).await?;
        if response.code() != 429 {
            return Ok(response);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    Err(Failure::new("cli poll still rate-limited after backoff"))
}

/// The scenario: start, approve in the browser, collect the key once.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let anonymous = ApiClient::anonymous(&env.api_base())?;

        env.section("The CLI asks");
        let started = anonymous
            .post("auth/cli/start", json!({ "device_name": "e2e-cli", "scopes": ["read"] }))
            .await?;
        accepted("device request started", &started)?;
        let start: Value = started.decode()?;
        let device_code =
            env.need("device code", start["device_code"].as_str().map(str::to_owned))?;
        let user_code = env.need("user code", start["user_code"].as_str().map(str::to_owned))?;

        let polled = poll_cli(&anonymous, &device_code).await?;
        accepted("poll while pending", &polled)?;
        let pending: Value = polled.decode()?;
        env.eq(
            "still pending before approval",
            &pending["status"].as_str().unwrap_or(""),
            &"pending",
        );

        env.section("The browser approves");
        let shown = api.get(&format!("auth/cli/request?user_code={user_code}")).await?;
        accepted("request shown to the approver", &shown)?;
        let response = api.post("auth/cli/approve", json!({ "user_code": user_code })).await?;
        accepted("approved in the browser", &response)?;

        let collected = poll_cli(&anonymous, &device_code).await?;
        accepted("poll collects the key", &collected)?;
        let approved: Value = collected.decode()?;
        env.eq("the poll says approved", &approved["status"].as_str().unwrap_or(""), &"approved");
        let key = env.need("handed-over key", approved["key"].as_str().map(str::to_owned))?;

        env.section("The key signs in");
        let bearer = ApiClient::anonymous(&env.api_base())?;
        let response = bearer
            .send_with_headers(
                reqwest::Method::GET,
                "projects",
                None,
                std::time::Duration::from_secs(30),
                &[("authorization", &format!("Bearer {key}"))],
            )
            .await?;
        env.eq("the handed-over key reads projects", &response.code(), &200);

        let again = anonymous.post("auth/cli/poll", json!({ "device_code": device_code })).await?;
        env.is(
            "a second poll collects nothing",
            again.code() == 400 || again.code() == 429,
            || format!("status {}", again.code()),
        );
        Ok(())
    })
}
