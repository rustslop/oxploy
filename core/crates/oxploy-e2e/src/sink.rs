//! A local webhook sink: it keeps every body posted to it, so a scenario can
//! ask what reached it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// What the sink received so far.
type Hits = Arc<Mutex<Vec<String>>>;

/// A webhook sink on a free loopback port.
#[derive(Debug)]
pub struct Sink {
    addr: SocketAddr,
    hits: Hits,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl Sink {
    /// Start the sink.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let hits: Hits = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new().fallback(record).with_state(hits.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, hits, server: Some(server) })
    }

    /// Where the server under test reaches the sink.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Every body posted so far, in order.
    #[must_use]
    pub fn bodies(&self) -> Vec<String> {
        self.hits.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// How many bodies contain `needle`, as `grep -c needle sink.log` counted.
    #[must_use]
    pub fn count_containing(&self, needle: &str) -> usize {
        self.bodies().iter().filter(|body| body.contains(needle)).count()
    }

    /// Every body that is JSON, parsed, in the order they arrived.
    #[must_use]
    pub fn json_bodies(&self) -> Vec<Value> {
        self.bodies().iter().filter_map(|body| serde_json::from_str(body).ok()).collect()
    }

    /// Stop the sink and forget what it received.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn record(State(hits): State<Hits>, request: Request) -> Response {
    let body = axum::body::to_bytes(request.into_body(), 4 * 1024 * 1024).await.unwrap_or_default();
    hits.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(String::from_utf8_lossy(&body).to_string());
    StatusCode::OK.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_post_body_is_kept_in_order_and_counted_by_substring() {
        let sink = Sink::start().await.unwrap();
        let http = reqwest::Client::new();
        for body in [
            r#"{"type":"app_deploy"}"#,
            r#"{"type":"database_backup"}"#,
            "{\"type\":\"database_backup\",\"n\":2}\n",
        ] {
            let status =
                http.post(format!("{}/hook", sink.url())).body(body).send().await.unwrap().status();
            assert_eq!(status, reqwest::StatusCode::OK);
        }
        assert_eq!(sink.count_containing("database_backup"), 2);
        assert_eq!(sink.count_containing("app_deploy"), 1);
        assert_eq!(sink.count_containing("server_restart"), 0);
        assert_eq!(
            sink.bodies(),
            [
                r#"{"type":"app_deploy"}"#,
                r#"{"type":"database_backup"}"#,
                "{\"type\":\"database_backup\",\"n\":2}\n",
            ]
        );
        sink.stop().await;
    }

    #[tokio::test]
    async fn a_json_body_is_also_read_as_json_so_a_check_can_name_its_fields() {
        let sink = Sink::start().await.unwrap();
        let http = reqwest::Client::new();
        for body in [
            r#"{"title":"App Deploy","body":"Application \"whoami\" deployed successfully","severity":"info","timestamp":"2026-11-23T20:00:00+00:00","fields":{"app":"whoami","event":"app_deploy","image":"traefik/whoami:v1.10"}}"#,
            "not json at all",
            "whoami, in plain text",
        ] {
            http.post(format!("{}/hook", sink.url())).body(body).send().await.unwrap();
        }
        let json = sink.json_bodies();
        assert_eq!(json.len(), 1, "what is not JSON is not a JSON body");
        assert_eq!(json[0]["title"], "App Deploy");
        assert_eq!(json[0]["fields"]["app"], "whoami");
        assert_eq!(json[0]["fields"]["event"], "app_deploy");
        // Counting by text sees every body, JSON or not.
        assert_eq!(sink.bodies().len(), 3);
        assert_eq!(sink.count_containing("whoami"), 2);
        sink.stop().await;
    }

    #[tokio::test]
    async fn any_path_answers_ok_so_a_misconfigured_endpoint_is_visible_not_dropped() {
        let sink = Sink::start().await.unwrap();
        let http = reqwest::Client::new();
        let status = http.post(sink.url()).body("x").send().await.unwrap().status();
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(sink.bodies(), ["x"]);
        sink.stop().await;
    }
}
