//! A stand-in for the Telegram Bot API the panel sends to.
//!
//! The panel is pointed at it with `OXPLOY_TELEGRAM_API_BASE` (the same
//! override a self-hosted Telegram Bot API server is reached through), so a
//! browser or scenario run proves a message lands in the thread of its event
//! without a real bot. It answers `{"ok": true}` to every `sendMessage` and
//! keeps each body, which the suite reads back at `/__e2e__/messages`.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::Request;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// What the stand-in received so far.
type Sent = Arc<Mutex<Vec<String>>>;

/// A Telegram Bot API stand-in on a free loopback port.
#[derive(Debug)]
pub struct Telegram {
    addr: SocketAddr,
    sent: Sent,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl Telegram {
    /// Start the stand-in.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let sent: Sent = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new()
            .route("/__e2e__/messages", get(messages))
            .fallback(record)
            .with_state(sent.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, sent, server: Some(server) })
    }

    /// The base URL to give the panel: it posts to `/bot<token>/sendMessage` under it.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Every body posted so far, in order.
    #[must_use]
    pub fn bodies(&self) -> Vec<String> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Stop the stand-in and forget what it received.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn messages(State(sent): State<Sent>) -> Response {
    let bodies: Vec<Value> = sent
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(|body| serde_json::from_str(body).ok())
        .collect();
    axum::Json(serde_json::json!({ "messages": bodies })).into_response()
}

async fn record(State(sent): State<Sent>, request: Request) -> Response {
    let body = axum::body::to_bytes(request.into_body(), 4 * 1024 * 1024).await.unwrap_or_default();
    sent.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(String::from_utf8_lossy(&body).to_string());
    axum::Json(serde_json::json!({ "ok": true, "result": {} })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_sent_message_is_kept_and_answered_ok() {
        let stand_in = Telegram::start().await.unwrap();
        let http = reqwest::Client::new();
        let answer = http
            .post(format!("{}/bot123456:ABC/sendMessage", stand_in.url()))
            .json(&serde_json::json!({ "chat_id": "-1001", "text": "hi", "message_thread_id": "777" }))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), axum::http::StatusCode::OK);
        let body: Value = answer.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(stand_in.bodies().len(), 1);
        let listed: Value = http
            .get(format!("{}/__e2e__/messages", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            listed["messages"],
            serde_json::json!([{ "chat_id": "-1001", "text": "hi", "message_thread_id": "777" }])
        );
        stand_in.stop().await;
    }
}
