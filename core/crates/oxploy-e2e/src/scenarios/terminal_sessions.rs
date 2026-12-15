//! Persistent shared terminal sessions and the run-command API on node B
//! (SRV-028, P11.S12).
//!
//! A session survives the browser leaving, a reconnecting browser reads its
//! scrollback, two attached browsers see the same output, and a command run
//! through the API leaves one audit row.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::terminal_ws;
use crate::Failure;
use crate::env::Env;

/// The scenario: a named session over SSH to node B and a command through the API.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let cookie = env.need("session cookie", api.cookie_header())?;

        env.section("A named session on node B");
        let created = api
            .post(
                "terminals",
                json!({"name": "e2e-ssh", "server_id": server.id, "cols": 80, "rows": 24}),
            )
            .await?;
        env.eq("creating a named session on node B answers 201", &created.code(), &201);
        let session: Value = created.decode()?;
        let session_id = env.need("session id", session["id"].as_str().map(str::to_owned))?;
        let url = api.ws_url(&format!("ws/terminals/{session_id}"))?;

        let mut first = terminal_ws::connect(&url, &cookie).await.map_err(Failure::new)?;
        terminal_ws::send(&mut first, "echo first-ssh\n").await.map_err(Failure::new)?;
        let seen = terminal_ws::read_until(&mut first, "first-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("the SSH session shell answers", seen.contains("first-ssh"), || {
            format!("received {:?}", &seen[..seen.len().min(200)])
        });
        let _ = terminal_ws::close(first).await;

        env.section("The session outlives the browser and keeps its scrollback");
        let mut second = terminal_ws::connect(&url, &cookie).await.map_err(Failure::new)?;
        let replay = terminal_ws::read_until(&mut second, "first-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("a reconnecting browser reads the scrollback", replay.contains("first-ssh"), || {
            format!("received {:?}", &replay[..replay.len().min(200)])
        });
        terminal_ws::send(&mut second, "echo after-ssh\n").await.map_err(Failure::new)?;
        let seen = terminal_ws::read_until(&mut second, "after-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("the session goes on after the reconnect", seen.contains("after-ssh"), || {
            format!("received {:?}", &seen[..seen.len().min(200)])
        });
        let _ = terminal_ws::close(second).await;

        env.section("Two browsers attached at once see the same output");
        let mut left = terminal_ws::connect(&url, &cookie).await.map_err(Failure::new)?;
        let _ = terminal_ws::read_until(&mut left, "after-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        let mut right = terminal_ws::connect(&url, &cookie).await.map_err(Failure::new)?;
        let _ = terminal_ws::read_until(&mut right, "after-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        terminal_ws::send(&mut left, "echo both-ssh\n").await.map_err(Failure::new)?;
        let left_seen = terminal_ws::read_until(&mut left, "both-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        let right_seen = terminal_ws::read_until(&mut right, "both-ssh", Duration::from_secs(60))
            .await
            .map_err(Failure::new)?;
        env.is("the typing browser sees the output", left_seen.contains("both-ssh"), || {
            format!("received {:?}", &left_seen[..left_seen.len().min(200)])
        });
        env.is("the other browser sees it too", right_seen.contains("both-ssh"), || {
            format!("received {:?}", &right_seen[..right_seen.len().min(200)])
        });
        let _ = terminal_ws::close(left).await;
        let _ = terminal_ws::close(right).await;

        env.section("A command through the API is answered and audited");
        let executed = api
            .post(
                "terminals/execute",
                json!({"server_id": server.id, "command": "echo e2e-exec-ok"}),
            )
            .await?;
        env.eq("the command answers 200", &executed.code(), &200);
        let body: Value = executed.decode()?;
        env.eq("the command exits 0", &body["exit_code"], &json!(0));
        env.is(
            "the command output is answered",
            body["stdout"].as_str().is_some_and(|text| text.contains("e2e-exec-ok")),
            || format!("answered {body}"),
        );
        let rows = terminal_ws::audit_rows(&api, "terminal.execute").await?;
        let matching: Vec<&Value> =
            rows.iter().filter(|row| row.to_string().contains("echo e2e-exec-ok")).collect();
        env.eq("one terminal.execute row is written", &matching.len(), &1);
        env.is(
            "the audit row keeps the command and its exit code",
            matching.first().is_some_and(|row| {
                row["metadata"].as_str().is_some_and(|metadata| {
                    metadata.contains("echo e2e-exec-ok") && metadata.contains("\"exit_code\":0")
                })
            }),
            || format!("rows {matching:?}"),
        );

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
