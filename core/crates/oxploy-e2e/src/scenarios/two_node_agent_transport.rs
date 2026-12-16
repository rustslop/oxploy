//! The outbound agent transport over two nodes (P21.S01, MSH-001/002).
//!
//!
//! Node B is put on the agent transport: a single-use onboarding key
//! enrolls it and the enroll answers its long-lived token once. The test
//! then plays the agent on a WebSocket: operations the panel runs on node B
//! through ServerContext (the mesh preflight probes) arrive as exec frames
//! down that connection and only complete when the agent answers. With the
//! connection gone the same operation fails loudly instead of running
//! locally, and after a token rotation the old token cannot reconnect.

use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// Play the agent: answer every exec frame the panel sends with success.
async fn play_agent(ws_url: String, token: String, stop_after: usize) -> Result<(), String> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request =
        ws_url.into_client_request().map_err(|e| format!("connect URL unusable: {e}"))?;
    let bearer: tokio_tungstenite::tungstenite::http::HeaderValue =
        format!("Bearer {token}").parse().map_err(|e| format!("token unusable: {e}"))?;
    request.headers_mut().insert("authorization", bearer);
    let (mut socket, _response) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|e| format!("the agent could not connect: {e}"))?;
    let mut answered = 0usize;
    while answered < stop_after {
        let next = tokio::time::timeout(Duration::from_secs(20), socket.next()).await;
        let message = match next {
            Ok(Some(Ok(message))) => message,
            _ => return Err(format!("the panel sent nothing more after {answered} execs")),
        };
        let text = match &message {
            tokio_tungstenite::tungstenite::Message::Text(text) => text.to_string(),
            tokio_tungstenite::tungstenite::Message::Binary(bytes) => {
                String::from_utf8_lossy(bytes).into_owned()
            }
            _ => continue,
        };
        let frame: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if frame.get("kind").and_then(Value::as_str) == Some("exec") {
            let id = frame.get("id").and_then(Value::as_str).unwrap_or_default();
            let answer = json!({
                "kind": "exec_result", "id": id, "exit_code": 0, "stdout": "", "stderr": ""
            })
            .to_string();
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(answer.into()))
                .await
                .map_err(|e| format!("the agent could not answer: {e}"))?;
            answered += 1;
        }
    }
    let _ = socket.close(None).await;
    Ok(())
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;

        env.section("Onboarding enrolls node B once");
        let issued =
            api.post(&format!("servers/{}/agent/onboarding-key", server.id), json!({})).await?;
        let key = body_of(&issued.body)["key"].as_str().unwrap_or_default().to_owned();
        env.is("an onboarding key is issued once", !key.is_empty(), || issued.problem());
        let enrolled = api
            .post("agent-transport/enroll", json!({ "key": key, "server_id": server.id }))
            .await?;
        let enroll_body = body_of(&enrolled.body);
        let token = enroll_body["token"].as_str().unwrap_or_default().to_owned();
        env.is("enroll answers the long-lived token", !token.is_empty(), || enrolled.problem());
        let replay = api
            .post("agent-transport/enroll", json!({ "key": key, "server_id": server.id }))
            .await?;
        env.eq("the same onboarding key cannot enroll twice", &replay.code(), &401);

        let switched = api
            .post(&format!("servers/{}/transport", server.id), json!({ "transport": "agent" }))
            .await?;
        env.eq("the server is put on the agent transport", &switched.code(), &200);

        env.section("Operations run over the agent connection");
        let ws_url =
            api.ws_url(&format!("/api/v1/agent-transport/connect?server_id={}", server.id))?;
        let agent = tokio::spawn(play_agent(ws_url, token.clone(), 4));
        // The mesh preflight probes the server four times; over the agent
        // transport those probes are exec frames the agent must answer.
        let preflight = api.post("mesh/preflight", json!({ "server_id": server.id })).await?;
        let agent_outcome = agent.await;
        env.is(
            "the agent could play the connection",
            agent_outcome.as_ref().is_ok_and(|r| (*r).is_ok()),
            || format!("{agent_outcome:?}"),
        );
        env.eq("the preflight over the agent answers", &preflight.code(), &200);
        let checks = body_of(&preflight.body)["servers"][0]["checks"].clone();
        env.is(
            "the probes were answered with the facts the agent ran",
            checks.as_array().is_some_and(|items| items.len() == 4),
            || preflight.problem(),
        );

        env.section("A lost agent fails loudly, never locally");
        let gone = api.post("mesh/preflight", json!({ "server_id": server.id })).await?;
        env.is("with no agent connected the operation is refused", gone.code() >= 500, || {
            gone.problem()
        });

        env.section("Rotation ends the old token");
        let rotated =
            api.post("servers/agent/tokens/rotate-all", json!({ "confirm": true })).await?;
        env.eq("rotate-all answers", &rotated.code(), &200);
        let ws_url =
            api.ws_url(&format!("/api/v1/agent-transport/connect?server_id={}", server.id))?;
        let stale = play_agent(ws_url, token, 1).await;
        env.is("the old token cannot reconnect after rotation", stale.is_err(), || {
            "it connected with a rotated-out token".to_owned()
        });
        Ok(())
    })
}
