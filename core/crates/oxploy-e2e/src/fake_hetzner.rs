//! A stand-in for the Hetzner Cloud API (CLD-001, CLD-002).
//!
//! The panel is pointed at it with `OXPLOY_HETZNER_API_BASE` (the same
//! override `oxploy-cloud` reads), so the browser suite proves the cloud
//! token and create-server forms without a real Hetzner account. It serves
//! one region, one server type and one image, accepts the key upload and
//! creates server 42 at the address it was started with: the browser stack
//! gives it node B's address, so the provision job that follows really
//! reaches SSH, installs what it needs and marks the server ready.

use std::net::SocketAddr;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// What the stand-in's answers name as the server's address.
#[derive(Debug, Clone)]
struct Shared {
    ip: String,
}

/// A Hetzner API stand-in on a free loopback port.
#[derive(Debug)]
pub struct FakeHetzner {
    addr: SocketAddr,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl FakeHetzner {
    /// Start the stand-in, creating its server at `ip`.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start(ip: &str) -> Result<Self, E2eError> {
        let router = Router::new().fallback(serve).with_state(Shared { ip: ip.to_owned() });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, server: Some(server) })
    }

    /// The base URL to give the panel as `OXPLOY_HETZNER_API_BASE`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stop the stand-in.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

/// The one server the stand-in knows, as Hetzner shapes it.
fn server(state: &Shared, name: &str) -> Value {
    json!({
        "id": 42,
        "name": name,
        "status": "running",
        "public_net": { "ipv4": { "ip": state.ip } },
        "datacenter": { "location": { "name": "fsn1" } },
        "server_type": { "name": "cx22" },
        "image": { "name": "ubuntu-24.04" },
        "created": "2026-01-01T00:00:00+00:00"
    })
}

/// A JSON answer.
fn answer(status: StatusCode, body: Value) -> Response {
    (status, axum::Json(body)).into_response()
}

async fn serve(State(state): State<Shared>, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let body = if method == Method::POST || method == Method::PUT || method == Method::PATCH {
        match axum::body::to_bytes(request.into_body(), 1024 * 1024).await {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    } else {
        Value::Null
    };
    let named = body
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("e2e-cloud");
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match (method, segments.as_slice()) {
        (Method::GET, ["locations"]) => answer(
            StatusCode::OK,
            json!({"locations": [{"name": "fsn1", "city": "Falkenstein", "country": "DE"}]}),
        ),
        (Method::GET, ["server_types"]) => answer(
            StatusCode::OK,
            json!({"server_types": [{
                "name": "cx22",
                "cores": 2,
                "memory": 4,
                "disk": 40,
                "architecture": {"x86": true},
                "locations": [{"location": "fsn1", "available": true, "deprecation": null}]
            }]}),
        ),
        (Method::GET, ["images"]) => answer(
            StatusCode::OK,
            json!({"images": [{
                "name": "ubuntu-24.04",
                "os_flavor": "ubuntu",
                "os_version": "24.04",
                "architecture": "x86"
            }]}),
        ),
        (Method::GET, ["ssh_keys"]) => answer(
            StatusCode::OK,
            json!({"ssh_keys": [{"id": 7, "name": "oxploy", "public_key": "ssh-ed25519 AAAAC3test"}]}),
        ),
        (Method::POST, ["ssh_keys"]) => {
            let public_key = body.get("public_key").and_then(Value::as_str).unwrap_or_default();
            answer(
                StatusCode::CREATED,
                json!({"ssh_key": {"id": 7, "name": named, "public_key": public_key}}),
            )
        }
        (Method::GET, ["servers"]) => {
            answer(StatusCode::OK, json!({"servers": [server(&state, named)]}))
        }
        (Method::POST, ["servers"]) => {
            answer(StatusCode::CREATED, json!({"server": server(&state, named)}))
        }
        (Method::GET, ["servers", _]) => {
            answer(StatusCode::OK, json!({"server": server(&state, named)}))
        }
        (Method::DELETE, ["servers", _]) => StatusCode::NO_CONTENT.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}
