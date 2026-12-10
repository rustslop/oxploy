//! Pushing ticks to the panel.
//!
//! A batch goes to the panel with the token of the server as a bearer
//! credential, and is taken or refused as a whole. The panel is asked for
//! nothing else, and nothing is fetched: the agent only ever connects out.

use std::time::Duration;

use oxploy_domain::agent::{Ingested, MAX_TICKS_PER_BATCH, MetricsBatch, PROTOCOL_VERSION, Tick};
use reqwest::StatusCode;

use crate::config::Config;

/// How long one request may take, the connection and the body both.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The most of a refusal the panel writes that is kept for the log.
const MAX_DETAIL_CHARS: usize = 300;

/// What the panel came of a batch.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The panel took the batch.
    Taken(Ingested),
    /// The panel took nothing. It will take nothing this agent sends until
    /// someone changes something: the token is not the server's any more, or
    /// the batch is not one it takes. What is buffered stays.
    Refused(String),
    /// The panel could not be reached, or did not answer as itself. What is
    /// buffered stays, and is sent again at the next tick.
    Away(String),
    /// The batch is more than the panel takes in one request.
    TooLarge,
}

/// Sends batches to the panel.
#[derive(Debug)]
pub struct Pusher {
    client: reqwest::Client,
    url: String,
    token: String,
    server_id: String,
    version: String,
}

impl Pusher {
    /// A pusher for the agent `config` describes.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built, as for a certificate `ca_file`
    /// does not hold.
    pub fn new(config: &Config) -> Result<Self, String> {
        let mut builder = reqwest::Client::builder().timeout(REQUEST_TIMEOUT);
        if let Some(path) = &config.ca_file {
            let pem = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let certificate = reqwest::Certificate::from_pem(&pem)
                .map_err(|e| format!("{} holds no certificate: {e}", path.display()))?;
            builder = builder.add_root_certificate(certificate);
        }
        let client =
            builder.build().map_err(|e| format!("the HTTP client could not be built: {e}"))?;
        Ok(Self {
            client,
            url: config.push_url.clone(),
            token: config.token.clone(),
            server_id: config.server_id.clone(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        })
    }

    /// The version of this agent, as it names itself to the panel.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Push `ticks`, at most [`MAX_TICKS_PER_BATCH`] of them.
    pub async fn push(&self, ticks: Vec<Tick>) -> Outcome {
        debug_assert!(
            ticks.len() <= MAX_TICKS_PER_BATCH,
            "a batch carries at most MAX_TICKS_PER_BATCH ticks"
        );
        let batch = MetricsBatch {
            protocol: PROTOCOL_VERSION,
            agent_version: self.version.clone(),
            server_id: self.server_id.clone(),
            ticks,
        };
        let body = match serde_json::to_vec(&batch) {
            Ok(body) => body,
            Err(e) => return Outcome::Refused(format!("the batch could not be written: {e}")),
        };
        let request = self
            .client
            .post(&self.url)
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        let answer = match request.send().await {
            Ok(answer) => answer,
            Err(e) => return Outcome::Away(describe(&e)),
        };
        let status = answer.status();
        if status.is_success() {
            let ingested = answer.json::<Ingested>().await.unwrap_or(Ingested {
                host: 0,
                containers: 0,
                duplicates: 0,
            });
            return Outcome::Taken(ingested);
        }
        let detail = answer.text().await.unwrap_or_default();
        let detail = detail.chars().take(MAX_DETAIL_CHARS).collect::<String>();
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Outcome::Refused(format!(
                "the panel refused the token of the server ({status}): it was revoked or \
                 rotated. Install the agent again, or give it the token the panel answered then"
            )),
            StatusCode::PAYLOAD_TOO_LARGE => Outcome::TooLarge,
            status if status.is_client_error() => {
                Outcome::Refused(format!("the panel refused the batch ({status}): {detail}"))
            }
            status => Outcome::Away(format!("the panel answered {status}: {detail}")),
        }
    }
}

/// Why a request did not reach the panel, without the URL: the URL names the
/// server, and is for the log at the start of the agent alone.
fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "the panel did not answer in time".to_owned();
    }
    if error.is_connect() {
        return "the panel could not be connected to".to_owned();
    }
    let mut said = error.to_string();
    if let Some(url) = error.url() {
        said = said.replace(url.as_str(), "the panel");
    }
    said
}
