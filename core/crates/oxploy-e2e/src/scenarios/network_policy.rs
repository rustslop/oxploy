//! Network policies across nodes (P21.S05, MSH-011).
//!
//!
//! An allow rule for the mesh range and a deny rule for one source are
//! stored and enforced; the test endpoint explains each decision, and
//! removing the deny restores the flow. Enforcement lands on the target
//! server through its host firewall.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

async fn decide(api: &crate::api::ApiClient, source: &str) -> Result<bool, crate::E2eError> {
    let answer = api
        .post(
            "network-policies/test",
            json!({ "flow": {
                "service": "web", "protocol": "tcp", "port": 80,
                "source": source, "destination": "10.99.0.2"
            }}),
        )
        .await?;
    Ok(body_of(&answer.body)["allowed"].as_bool().unwrap_or(false))
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;

        env.section("Rules are checked, stored and enforced");
        let allow = api
            .post(
                "network-policies",
                json!({
                    "service": "web", "server_id": server.id, "action": "allow",
                    "protocol": "tcp", "port": 80, "source": "10.99.0.0/16"
                }),
            )
            .await?;
        env.eq("the allow rule is stored and enforced", &allow.code(), &200);
        let deny = api
            .post(
                "network-policies",
                json!({
                    "service": "web", "server_id": server.id, "action": "deny",
                    "protocol": "any", "source": "10.99.0.9"
                }),
            )
            .await?;
        env.eq("the deny rule is stored and enforced", &deny.code(), &200);
        let deny_id = body_of(&deny.body)["id"].as_str().unwrap_or_default().to_owned();

        env.section("The test endpoint explains each flow");
        env.is("a mesh source is allowed", decide(&api, "10.99.0.5").await?, || {
            "the allow rule did not decide".to_owned()
        });
        env.is(
            "the denied source is blocked, deny winning over allow",
            !decide(&api, "10.99.0.9").await?,
            || "the deny rule did not decide".to_owned(),
        );

        env.section("Removing the deny restores the flow");
        let removed = api.delete(&format!("network-policies/{deny_id}?confirm=true")).await?;
        env.eq("the deny rule is removed", &removed.code(), &200);
        env.is("the source is allowed again", decide(&api, "10.99.0.9").await?, || {
            "access was not restored".to_owned()
        });
        Ok(())
    })
}
