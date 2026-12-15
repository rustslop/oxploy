//! Resizing the terminal behind a socket on node B (SRV-029, P11.S14).
//!
//! A resize control message resizes the SSH PTY and is never typed into the
//! shell; a named session takes the last size a browser attached to it asked
//! for.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::terminal_ws;
use crate::Failure;
use crate::env::Env;

async fn wait_for_size(
    api: &crate::api::ApiClient,
    session_id: &str,
    cols: u16,
    rows: u16,
) -> Result<Value, Failure> {
    let mut last = json!(null);
    for _ in 0..50 {
        let answer = api.get(&format!("terminals/{session_id}")).await?;
        if answer.code() != 200 {
            return Err(Failure::new(format!(
                "GET terminals/{session_id} answered {}",
                answer.problem()
            )));
        }
        let body: Value = answer.decode()?;
        if body["cols"] == json!(cols) && body["rows"] == json!(rows) {
            return Ok(body);
        }
        last = body;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err(Failure::new(format!("the session never took {cols}x{rows}: {last}")))
}

/// The scenario: resizing the SSH terminal and a named session on node B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let cookie = env.need("session cookie", api.cookie_header())?;

        env.section("Resizing the SSH terminal on node B");
        let terminal_url = api.ws_url(&format!("ws/terminal?server_id={}", server.id))?;
        let mut socket =
            terminal_ws::connect(&terminal_url, &cookie).await.map_err(Failure::new)?;
        terminal_ws::send(&mut socket, "echo resize-ready\n").await.map_err(Failure::new)?;
        let _ = terminal_ws::read_until(&mut socket, "resize-ready", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        terminal_ws::send(&mut socket, r#"{"type":"resize","cols":111,"rows":37}"#)
            .await
            .map_err(Failure::new)?;
        terminal_ws::send(&mut socket, "stty size\n").await.map_err(Failure::new)?;
        let sized = terminal_ws::read_until(&mut socket, "37 111", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("the SSH shell takes the size asked", sized.contains("37 111"), || {
            format!("received {:?}", &sized[..sized.len().min(200)])
        });
        env.is(
            "the resize message is not typed into the SSH shell",
            !sized.contains("\"type\":\"resize\""),
            || format!("received {:?}", &sized[..sized.len().min(300)]),
        );
        let _ = terminal_ws::close(socket).await;

        env.section("A named session on node B has one size: the last one asked");
        let created = api
            .post(
                "terminals",
                json!({
                    "name": "e2e-resize",
                    "server_id": server.id,
                    "cols": 80,
                    "rows": 24
                }),
            )
            .await?;
        env.eq("creating the named session answers 201", &created.code(), &201);
        let session: Value = created.decode()?;
        let session_id = env.need("session id", session["id"].as_str().map(str::to_owned))?;
        let session_url = api.ws_url(&format!("ws/terminals/{session_id}"))?;
        let mut first = terminal_ws::connect(&session_url, &cookie).await.map_err(Failure::new)?;
        terminal_ws::send(&mut first, r#"{"type":"resize","cols":100,"rows":30}"#)
            .await
            .map_err(Failure::new)?;
        let _ = wait_for_size(&api, &session_id, 100, 30).await?;
        let mut second = terminal_ws::connect(&session_url, &cookie).await.map_err(Failure::new)?;
        terminal_ws::send(&mut second, r#"{"type":"resize","cols":120,"rows":40}"#)
            .await
            .map_err(Failure::new)?;
        let view = wait_for_size(&api, &session_id, 120, 40).await?;
        env.eq("the session view keeps the last size", &view["cols"], &json!(120));
        env.eq("and its rows", &view["rows"], &json!(40));
        terminal_ws::send(&mut second, "stty size\n").await.map_err(Failure::new)?;
        let sized = terminal_ws::read_until(&mut second, "40 120", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("the session shell takes the last size asked", sized.contains("40 120"), || {
            format!("received {:?}", &sized[..sized.len().min(200)])
        });
        env.is(
            "the resize message is not typed into the session shell",
            !sized.contains("\"type\":\"resize\""),
            || format!("received {:?}", &sized[..sized.len().min(300)]),
        );
        let _ = terminal_ws::close(first).await;
        let _ = terminal_ws::close(second).await;
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("terminals/{session_id}"),
                Some(json!({"confirm": true}).to_string()),
                Duration::from_secs(30),
            )
            .await?;
        env.eq("deleting the session answers 204", &deleted.code(), &204);
        Ok(())
    })
}
