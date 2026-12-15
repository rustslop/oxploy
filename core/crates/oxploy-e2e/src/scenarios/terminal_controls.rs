//! Terminal access controls on a live SSH terminal to node B (SRV-020,
//! P11.S06).
//!
//! The disabled terminal refuses the upgrade and is audited; a live terminal
//! writes its connect and disconnect rows to the audit log.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::terminal_ws;
use crate::Failure;
use crate::env::Env;

/// The scenario: controls and audit rows on node B's terminal.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let cookie = env.need("session cookie", api.cookie_header())?;
        let url = api.ws_url(&format!("ws/terminal?server_id={}", server.id))?;

        env.section("A disabled terminal refuses the upgrade and is audited");
        let response = api
            .put(&format!("servers/{}/security/terminal", server.id), json!({"enabled": false}))
            .await?;
        env.eq("turning the terminal off is accepted", &response.code(), &200);
        let refused = terminal_ws::connect(&url, &cookie).await;
        env.is("a disabled terminal refuses the WebSocket upgrade", refused.is_err(), || {
            String::from("the upgrade succeeded")
        });
        let denied = terminal_ws::wait_audit_row(&api, "terminal.denied", &server.id).await?;
        env.is("the refusal is in the audit log", denied.is_some(), || {
            format!("no terminal.denied row names server {}", server.id)
        });

        env.section("A live terminal on node B writes connect and disconnect rows");
        let response = api
            .put(
                &format!("servers/{}/security/terminal", server.id),
                json!({"enabled": true, "allowedIps": []}),
            )
            .await?;
        env.eq(
            "turning the terminal on with an empty allow-list is accepted",
            &response.code(),
            &200,
        );
        let seen = terminal_ws::until(
            &url,
            &cookie,
            Some("echo controls-live-ok\n"),
            "controls-live-ok",
            Duration::from_secs(60),
        )
        .await;
        env.is(
            "the SSH terminal on node B answers",
            seen.as_ref().is_ok_and(|text| text.contains("controls-live-ok")),
            || match &seen {
                Err(error) => error.clone(),
                Ok(text) => format!("received {:?}", &text[..text.len().min(200)]),
            },
        );
        let connected = terminal_ws::wait_audit_row(&api, "terminal.connect", &server.id).await?;
        env.is("terminal.connect is audited for the server", connected.is_some(), || {
            format!("no terminal.connect row names server {}", server.id)
        });
        let disconnected =
            terminal_ws::wait_audit_row(&api, "terminal.disconnect", &server.id).await?;
        env.is("terminal.disconnect is audited for the server", disconnected.is_some(), || {
            format!("no terminal.disconnect row names server {}", server.id)
        });
        Ok(())
    })
}
