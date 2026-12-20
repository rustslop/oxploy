//! A stand-in for the local ngrok agent API the delivery check reads.
//!
//! The panel is pointed at it with `OXPLOY_NGROK_API_BASE`. It serves
//! `GET /api/tunnels` with one running tunnel, or none when the scenario
//! switches it off, so the connector probe is exercised without an ngrok
//! account or agent.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// A local fake ngrok agent API for e2e.
#[derive(Debug)]
pub struct FakeNgrok {
    addr: SocketAddr,
    active: Arc<AtomicBool>,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl FakeNgrok {
    /// Start the fake ngrok agent API with one tunnel running.
    pub async fn start() -> Result<Self, E2eError> {
        let active = Arc::new(AtomicBool::new(true));
        let router = Router::new().route("/api/tunnels", get(tunnels)).with_state(active.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, active, server: Some(server) })
    }

    /// Base URL of the fake agent API.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Whether the fake agent reports a running tunnel.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }

    /// Stop the fake server.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn tunnels(State(active): State<Arc<AtomicBool>>) -> axum::Json<serde_json::Value> {
    if active.load(Ordering::Relaxed) {
        axum::Json(json!({
            "tunnels": [{
                "id": "e2e-ngrok",
                "public_url": "https://delivery.ngrok-free.app",
                "proto": "https",
                "config": { "addr": "http://127.0.0.1:80" }
            }]
        }))
    } else {
        axum::Json(json!({ "tunnels": [] }))
    }
}
