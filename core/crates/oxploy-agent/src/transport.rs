//! Outbound agent transport client (P21.S01, MSH-001).
//!
//! When enabled (OXPLOY_AGENT_TRANSPORT=agent), the agent dials the panel
//! WebSocket with the token of its server and holds it open: exec, file and
//! Docker frames arrive down that connection and answers go back up it, so
//! the server needs no inbound port at all. A refused dial (401: the token
//! was rotated or revoked) stops the transport for good instead of
//! retrying a credential the panel no longer accepts; other drops reconnect
//! with backoff. The frame execution itself is AgentSide from oxploy-infra,
//! shared with the panel's tests.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use oxploy_domain::mesh::AgentFrame;
use oxploy_infra::server::agent_transport::AgentSide;
use tracing::{debug, info, warn};

use crate::config::Config;

/// Connect (and reconnect) until the panel refuses the token.
pub async fn run(config: Config) {
    let side = AgentSide::new(config.docker_socket.clone());
    let mut backoff_secs = 1u64;
    loop {
        match connect_once(&config, &side).await {
            Outcome::Refused(reason) => {
                warn!(error = %reason, "the panel refused the agent transport connection; not retrying with a token it no longer accepts");
                return;
            }
            Outcome::Ended(reason) => {
                debug!(error = %reason, "the agent transport connection ended");
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
        backoff_secs = (backoff_secs * 2).min(60);
    }
}

enum Outcome {
    Refused(String),
    Ended(String),
}

async fn connect_once(config: &Config, side: &AgentSide) -> Outcome {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let mut request = match config.connect_url.as_str().into_client_request() {
        Ok(request) => request,
        Err(e) => return Outcome::Refused(format!("the connect URL is not usable: {e}")),
    };
    let bearer = format!("Bearer {}", config.token);
    let bearer_value = match bearer.parse() {
        Ok(value) => value,
        Err(e) => return Outcome::Refused(format!("the token cannot be sent: {e}")),
    };
    request.headers_mut().insert("authorization", bearer_value);

    let (stream, _response) = match tokio_tungstenite::connect_async(request).await {
        Ok(connected) => connected,
        Err(e) => {
            let text = e.to_string();
            if text.contains("401") || text.contains("Unauthorized") {
                return Outcome::Refused(text);
            }
            return Outcome::Ended(text);
        }
    };
    info!(server_id = %config.server_id, "the agent transport connection is up");
    let (mut sink, mut source) = stream.split();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<AgentFrame>(256);
    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&frame) else { continue };
            if sink.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.is_err()
            {
                break;
            }
        }
    });
    let mut ended = String::from("the panel closed the connection");
    while let Some(message) = source.next().await {
        match message {
            Ok(tokio_tungstenite::tungstenite::Message::Text(text)) => {
                match serde_json::from_str::<AgentFrame>(&text) {
                    Ok(frame) => {
                        side.handle(frame, &out_tx).await;
                    }
                    Err(e) => {
                        ended = format!("a frame from the panel could not be read: {e}");
                        break;
                    }
                }
            }
            Ok(tokio_tungstenite::tungstenite::Message::Ping(data)) => {
                let _ = out_tx.try_send(AgentFrame::Pong);
                let _ = data;
            }
            Ok(tokio_tungstenite::tungstenite::Message::Close(_)) => break,
            Ok(_) => {}
            Err(e) => {
                ended = e.to_string();
                break;
            }
        }
    }
    writer.abort();
    Outcome::Ended(ended)
}
