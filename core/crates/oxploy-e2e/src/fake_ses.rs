//! A stand-in for AWS SES v2 the panel can send raw email to.
//!
//! The panel is pointed at it with `OXPLOY_SES_API_BASE`. It accepts
//! `POST /v2/email/outbound-emails` and returns a MessageId.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

type Calls = Arc<Mutex<Vec<String>>>;

/// A local fake AWS SES v2 endpoint for e2e.
#[derive(Debug)]
pub struct FakeSes {
    addr: SocketAddr,
    calls: Calls,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl FakeSes {
    /// Start the fake SES server.
    pub async fn start() -> Result<Self, E2eError> {
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new()
            .route("/v2/email/outbound-emails", post(send_raw))
            .with_state(calls.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, calls, server: Some(server) })
    }

    /// Base URL of the fake SES endpoint.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Recorded request bodies.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Stop the fake server.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn send_raw(State(calls): State<Calls>, body: String) -> impl IntoResponse {
    calls.lock().unwrap_or_else(PoisonError::into_inner).push(body);
    (StatusCode::OK, axum::Json(json!({"MessageId":"ses-e2e-message-1"})))
}
