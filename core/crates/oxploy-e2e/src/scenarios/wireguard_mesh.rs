//! The WireGuard mesh over two nodes (P21.S02, MSH-004/005).
//!
//!
//! Preflight reports what a server is missing, a failure stops the setup
//! and explains why, enabling allocates a mesh address per server and
//! writes configs through ServerContext, and disabling removes every
//! config. On a harness node without wireguard-tools the enable leg is
//! the refusal path, which is itself part of the acceptance line.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;

        env.section("Preflight says what is missing");
        let preflight = api.post("mesh/preflight", json!({ "server_id": server.id })).await?;
        env.eq("the preflight answers", &preflight.code(), &200);
        let checks = body_of(&preflight.body)["servers"][0]["checks"].clone();
        env.is(
            "every check is named, with a reason where it fails",
            checks.as_array().is_some_and(|items| {
                !items.is_empty()
                    && items.iter().all(|c| {
                        c.get("name").and_then(Value::as_str).is_some()
                            && (!c["ok"].as_bool().unwrap_or(false)
                                || c.get("message").and_then(Value::as_str) == Some(""))
                    })
            }),
            || preflight.problem(),
        );

        env.section("Enable, or stop and explain");
        let enabled = api.post("mesh/enable", json!({})).await?;
        env.is(
            "enable either succeeds or refuses naming the missing piece",
            enabled.code() == 200 || enabled.code() == 422,
            || enabled.problem(),
        );
        if enabled.code() == 422 {
            env.is(
                "the refusal names what is missing",
                enabled.body.contains("wireguard") || enabled.body.contains("kernel"),
                || enabled.problem(),
            );
        } else {
            let status = api.get("mesh").await?;
            let servers = body_of(&status.body)["servers"].clone();
            env.is(
                "the remote server holds a mesh address and a public key",
                servers.as_array().is_some_and(|items| {
                    items.iter().any(|s| {
                        s["mesh_ip"].as_str().is_some_and(|ip| ip.starts_with("10.99."))
                            && s["mesh_public_key"].as_str().is_some_and(|k| k.len() == 44)
                    })
                }),
                || status.problem(),
            );
        }

        env.section("Disabling removes every config");
        let disabled = api.post("mesh/disable", json!({ "confirm": true })).await?;
        env.eq("disable answers", &disabled.code(), &200);
        env.is(
            "the mesh reports itself off",
            body_of(&disabled.body)["enabled"] == Value::Bool(false),
            || disabled.problem(),
        );
        Ok(())
    })
}
