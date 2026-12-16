//! A stand-in for the Cloudflare API the panel asks through a DNS provider.
//!
//! The panel is pointed at it with `OXPLOY_DNS_API_BASE` (the same override
//! its own tests use, `AppState::dns_api_base`), so a browser or scenario run
//! proves what a provider token does without a real Cloudflare account. It
//! serves one zone `e2e.test`, holds the DNS records that were made on it,
//! answers the Cloudflare Tunnel endpoints a tunnel made at Cloudflare goes
//! through, and keeps every request it saw, which the suite reads back at
//! `/__e2e__/calls`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::{Query, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// The zone the stand-in serves.
const ZONE_ID: &str = "e2ezone0000000000000000000000001";

/// The Cloudflare account the stand-in holds.
const ACCOUNT_ID: &str = "e2eaccount00000000000000000000001";

/// What the stand-in received so far, as `METHOD path?query` lines.
type Calls = Arc<Mutex<Vec<String>>>;

/// The DNS records the stand-in holds, and the tunnels it made.
#[derive(Debug, Default)]
struct State_ {
    records: Vec<Value>,
    tunnels: Vec<Value>,
    next_id: u64,
}

/// The state the handlers share.
type Shared = Arc<Mutex<State_>>;

/// A Cloudflare API stand-in on a free loopback port.
#[derive(Debug)]
pub struct Cloudflare {
    addr: SocketAddr,
    calls: Calls,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl Cloudflare {
    /// Start the stand-in.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let state: Shared = Arc::new(Mutex::new(State_::default()));
        let router = Router::new()
            .route("/__e2e__/calls", get(seen))
            .fallback(serve)
            .with_state((calls.clone(), state.clone()));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, calls, server: Some(server) })
    }

    /// The base URL to give the panel as `OXPLOY_DNS_API_BASE`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Every request the stand-in saw, as `METHOD path?query` lines, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Stop the stand-in and forget what it saw.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

/// What the stand-in received so far, for the suite to assert against.
async fn seen(State((calls, _state)): State<(Calls, Shared)>) -> Response {
    let lines = calls.lock().unwrap_or_else(PoisonError::into_inner).clone();
    axum::Json(json!({ "calls": lines })).into_response()
}

/// A Cloudflare-shaped answer of success.
fn ok(result: &Value) -> Response {
    (StatusCode::OK, axum::Json(json!({ "success": true, "errors": [], "result": result })))
        .into_response()
}

/// A Cloudflare-shaped list answer: the rows under `result`, with the
/// pagination block a list carries beside it.
fn ok_list(rows: &Value) -> Response {
    (StatusCode::OK, axum::Json(json!({ "success": true, "errors": [], "result": rows, "result_info": { "page": 1, "total_pages": 1 } }))).into_response()
}

/// A Cloudflare-shaped refusal.
fn refused(status: StatusCode, message: &str) -> Response {
    (status, axum::Json(json!({ "success": false, "errors": [{ "message": message }] })))
        .into_response()
}

/// Whether the request carries any bearer token, as every real call does.
fn bearer(request: &Request) -> bool {
    request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("Bearer ") && value.len() > 7)
}

async fn serve(
    State((calls, state)): State<(Calls, Shared)>,
    Query(query): Query<HashMap<String, String>>,
    request: Request,
) -> Response {
    let method = request.method().clone();
    let path_text = request.uri().path().to_owned();
    let query_text = request.uri().query().unwrap_or_default().to_owned();
    calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(format!("{method} {path_text}?{query_text}"));
    if !bearer(&request) {
        return refused(StatusCode::UNAUTHORIZED, "no bearer token was presented");
    }
    let body = if method == Method::POST || method == Method::PATCH || method == Method::PUT {
        match axum::body::to_bytes(request.into_body(), 1024 * 1024).await {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            Err(_) => return refused(StatusCode::BAD_REQUEST, "the body could not be read"),
        }
    } else {
        Value::Null
    };
    // A fallback route captures no path parameters, so the segments are
    // taken from the URI the request arrived on.
    let segments: Vec<&str> = path_text.split('/').filter(|part| !part.is_empty()).collect();
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let response = match segments.as_slice() {
        ["zones"] | ["zones", _, "dns_records"] => {
            serve_zone_records(&mut state, method.as_str(), &segments, &query, &body)
        }
        ["zones", _, "dns_records", _] => {
            serve_record(&mut state, method.as_str(), &segments, &body)
        }
        ["accounts", ..] => serve_tunnels(&mut state, method.as_str(), &segments, &query, &body),
        _ => not_found(),
    };
    drop(state);
    response
}

/// The zone list and the records collection of the stand-in's one zone.
fn serve_zone_records(
    state: &mut State_,
    method: &str,
    segments: &[&str],
    query: &HashMap<String, String>,
    body: &Value,
) -> Response {
    match (method, segments) {
        ("GET", ["zones"]) => ok_list(&json!([{
            "id": ZONE_ID,
            "name": "e2e.test",
            "status": "active",
            "account": { "id": ACCOUNT_ID, "name": "E2E Account" },
        }])),
        ("GET", ["zones", zone, "dns_records"]) => {
            if *zone != ZONE_ID {
                return not_found();
            }
            let rows: Vec<Value> =
                state.records.iter().filter(|record| holds(record, query)).cloned().collect();
            ok_list(&json!(rows))
        }
        ("POST", ["zones", zone, "dns_records"]) => {
            if *zone != ZONE_ID {
                return not_found();
            }
            let id = format!("e2erecord{:012}", state.next_id);
            state.next_id += 1;
            let record = json!({
                "id": id,
                "type": body.get("type").and_then(Value::as_str).unwrap_or("A"),
                "name": body.get("name").and_then(Value::as_str).unwrap_or(""),
                "content": body.get("content").and_then(Value::as_str).unwrap_or(""),
                "ttl": body.get("ttl").and_then(Value::as_i64).unwrap_or(1),
                "proxied": body.get("proxied").and_then(Value::as_bool).unwrap_or(false),
                "comment": body.get("comment").and_then(Value::as_str).unwrap_or(""),
            });
            state.records.push(record.clone());
            ok(&record)
        }
        _ => not_found(),
    }
}

/// One record of the stand-in's zone, read, changed and deleted.
fn serve_record(state: &mut State_, method: &str, segments: &[&str], body: &Value) -> Response {
    match (method, segments) {
        ("GET", ["zones", zone, "dns_records", id]) => {
            if *zone != ZONE_ID {
                return not_found();
            }
            state
                .records
                .iter()
                .find(|record| record["id"] == *id)
                .cloned()
                .map_or_else(not_found, |record| ok(&record))
        }
        ("PATCH", ["zones", zone, "dns_records", id]) => {
            if *zone != ZONE_ID {
                return not_found();
            }
            let Some(record) = state.records.iter_mut().find(|record| record["id"] == *id) else {
                return not_found();
            };
            for field in ["name", "content", "comment"] {
                if let Some(value) = body.get(field).and_then(Value::as_str) {
                    record[field] = Value::String(value.to_owned());
                }
            }
            if let Some(ttl) = body.get("ttl").and_then(Value::as_i64) {
                record["ttl"] = Value::from(ttl);
            }
            if let Some(proxied) = body.get("proxied").and_then(Value::as_bool) {
                record["proxied"] = Value::from(proxied);
            }
            ok(record)
        }
        ("DELETE", ["zones", zone, "dns_records", id]) => {
            if *zone != ZONE_ID {
                return not_found();
            }
            let before = state.records.len();
            state.records.retain(|record| record["id"] != *id);
            if state.records.len() == before {
                return not_found();
            }
            ok(&json!({ "id": id }))
        }
        _ => not_found(),
    }
}

/// The tunnel endpoints of the stand-in's one account.
fn serve_tunnels(
    state: &mut State_,
    method: &str,
    segments: &[&str],
    query: &HashMap<String, String>,
    body: &Value,
) -> Response {
    match (method, segments) {
        ("GET", ["accounts", account, "cfd_tunnel"]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            let name = query.get("name").map_or_default(String::as_str);
            let rows: Vec<Value> = state
                .tunnels
                .iter()
                .filter(|tunnel| {
                    name.is_empty() || tunnel["name"] == Value::String(name.to_owned())
                })
                .cloned()
                .collect();
            ok_list(&json!(rows))
        }
        ("POST", ["accounts", account, "cfd_tunnel"]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            let id = format!("e2etunnel{:012}", state.next_id);
            state.next_id += 1;
            let name = body.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            let tunnel = json!({
                "id": id,
                "name": name,
                "status": "inactive",
                "token": format!("e2e-tunnel-token-{id}"),
            });
            state.tunnels.push(tunnel.clone());
            ok(&tunnel)
        }
        ("GET", ["accounts", account, "cfd_tunnel", id, "token"]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            state.tunnels.iter().find(|tunnel| tunnel["id"] == *id).map_or_else(not_found, |t| {
                let token = t["token"].clone();
                ok(&token)
            })
        }
        ("PUT", ["accounts", account, "cfd_tunnel", id, "configurations"]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            if !state.tunnels.iter().any(|tunnel| tunnel["id"] == *id) {
                return not_found();
            }
            ok(body)
        }
        ("DELETE", ["accounts", account, "cfd_tunnel", _id, "connections"]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            ok(&json!({}))
        }
        ("DELETE", ["accounts", account, "cfd_tunnel", id]) => {
            if *account != ACCOUNT_ID {
                return not_found();
            }
            let before = state.tunnels.len();
            state.tunnels.retain(|tunnel| tunnel["id"] != *id);
            if state.tunnels.len() == before {
                return not_found();
            }
            ok(&json!({ "id": id }))
        }
        _ => not_found(),
    }
}

/// Whether one held record answers a `GET /dns_records` query: the name and
/// the type the panel filters by.
fn holds(record: &Value, query: &HashMap<String, String>) -> bool {
    for field in ["name", "type"] {
        if let Some(wanted) = query.get(field)
            && !wanted.is_empty()
            && record[field] != Value::String(wanted.to_owned())
        {
            return false;
        }
    }
    true
}

fn not_found() -> Response {
    refused(StatusCode::NOT_FOUND, "the stand-in holds no such resource")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_record_is_made_listed_changed_and_deleted() {
        let stand_in = Cloudflare::start().await.unwrap();
        let http = reqwest::Client::new();
        let base = stand_in.url();
        let bearer = reqwest::header::HeaderValue::from_static("Bearer e2e-token");
        let made: Value = http
            .post(format!("{base}/zones/{ZONE_ID}/dns_records"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .json(&json!({ "type": "A", "name": "app.e2e.test", "content": "203.0.113.9", "comment": "made by oxploy" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(made["success"], true);
        let id = made["result"]["id"].as_str().unwrap().to_owned();
        let listed: Value = http
            .get(format!("{base}/zones/{ZONE_ID}/dns_records?name=app.e2e.test&type=A"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed["result"].as_array().map(Vec::len), Some(1));
        let changed: Value = http
            .patch(format!("{base}/zones/{ZONE_ID}/dns_records/{id}"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .json(&json!({ "content": "203.0.113.10" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(changed["result"]["content"], "203.0.113.10");
        let deleted = http
            .delete(format!("{base}/zones/{ZONE_ID}/dns_records/{id}"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(deleted.status(), StatusCode::OK);
        assert!(stand_in.calls().iter().any(|call| call.starts_with("POST /zones/")));
        stand_in.stop().await;
    }

    #[tokio::test]
    async fn a_tunnel_is_made_routed_and_deleted() {
        let stand_in = Cloudflare::start().await.unwrap();
        let http = reqwest::Client::new();
        let base = stand_in.url();
        let bearer = reqwest::header::HeaderValue::from_static("Bearer e2e-token");
        let made: Value = http
            .post(format!("{base}/accounts/{ACCOUNT_ID}/cfd_tunnel"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .json(&json!({ "name": "oxploy-server-1", "config_src": "cloudflare" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = made["result"]["id"].as_str().unwrap().to_owned();
        assert!(made["result"]["token"].as_str().unwrap().starts_with("e2e-tunnel-token"));
        let token: Value = http
            .get(format!("{base}/accounts/{ACCOUNT_ID}/cfd_tunnel/{id}/token"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(token["result"], made["result"]["token"]);
        let routed = http
            .put(format!("{base}/accounts/{ACCOUNT_ID}/cfd_tunnel/{id}/configurations"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .json(&json!({ "config": { "ingress": [] } }))
            .send()
            .await
            .unwrap();
        assert_eq!(routed.status(), StatusCode::OK);
        let deleted = http
            .delete(format!("{base}/accounts/{ACCOUNT_ID}/cfd_tunnel/{id}"))
            .header(reqwest::header::AUTHORIZATION, &bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(deleted.status(), StatusCode::OK);
        stand_in.stop().await;
    }

    #[tokio::test]
    async fn a_request_without_a_token_is_refused() {
        let stand_in = Cloudflare::start().await.unwrap();
        let http = reqwest::Client::new();
        let answer = http.get(format!("{}/zones", stand_in.url())).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
        let body: Value = answer.json().await.unwrap();
        assert_eq!(body["success"], false);
        stand_in.stop().await;
    }
}
