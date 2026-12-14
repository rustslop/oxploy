//! A stand-in for the releases API the panel reads for an update check.
//!
//! The panel is pointed at it with OXPLOY_RELEASES_URL (the same override a
//! fork deployment uses for its own releases), so a browser or scenario run
//! proves the check follows the configured releases without waiting on the
//! real host's rate limits. It answers the one latest release, tagged with
//! this workspace's version, at both paths the panel asks for: the list
//! (with its per_page query, for the changelog) and /latest.

use std::net::SocketAddr;

use axum::Router;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::E2eError;

/// The one release the stand-in serves, as the panel reads a release.
fn release(tag: &str) -> Value {
    serde_json::json!({
        "tag_name": tag,
        "name": tag,
        "body": "The stand-in release of the e2e stack.",
        "published_at": "2026-01-01T00:00:00Z",
        "html_url": "http://127.0.0.1/releases/" ,
        "prerelease": false,
    })
}

/// A releases stand-in on a free loopback port.
#[derive(Debug)]
pub struct Releases {
    addr: SocketAddr,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl Releases {
    /// Start the stand-in, serving the latest release of this workspace.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub async fn start() -> Result<Self, E2eError> {
        let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
        let router = Router::new().fallback(serve).with_state(tag);
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { addr, server: Some(server) })
    }

    /// The releases URL to give the panel: it asks /latest and the list of it.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/releases", self.addr)
    }

    /// Stop serving.
    pub async fn stop(mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }
}

async fn serve(State(tag): State<String>, request: Request) -> Response {
    let path = request.uri().path();
    if path.ends_with("/latest") {
        axum::Json(release(&tag)).into_response()
    } else if path.ends_with("/releases") {
        axum::Json(vec![release(&tag)]).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn latest_and_the_list_answer_the_same_tagged_release() {
        let stand_in = Releases::start().await.unwrap();
        let http = reqwest::Client::new();
        let latest: Value = http
            .get(format!("{}/latest", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(latest["tag_name"], format!("v{}", env!("CARGO_PKG_VERSION")));
        assert_eq!(latest["prerelease"], false);
        let listed: Vec<Value> = http
            .get(format!("{}?per_page=20", stand_in.url()))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["tag_name"], latest["tag_name"]);
        let missing =
            http.get(format!("http://{}/elsewhere", stand_in.addr)).send().await.unwrap().status();
        assert_eq!(missing, reqwest::StatusCode::NOT_FOUND);
        stand_in.stop().await;
    }
}
