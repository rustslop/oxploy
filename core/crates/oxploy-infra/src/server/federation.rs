//! Federation client (P21.S03, MSH-008..010): one panel calling another.
//!
//! A peer is reached with the scoped grant token this panel was issued for
//! it. Snapshots are fetched, cached on the peer row, and stamped; a peer
//! that cannot be reached updates its error and keeps its last snapshot,
//! marked stale by age (oxploy-domain decides staleness). Remote deploy,
//! stop and logs go to the federation agent endpoints of the peer; every
//! action is audited on both sides (here by the API layer, there by the
//! agent endpoints).

use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde_json::Value;
use tracing::instrument;

use crate::db::entities::federation_peer;

/// Why a call to a peer panel failed.
#[derive(Debug, thiserror::Error)]
pub enum FederationError {
    /// The peer could not be reached (network or timeout).
    #[error("the peer panel could not be reached: {0}")]
    Unreachable(String),
    /// The peer answered with a failure status.
    #[error("the peer panel answered {status}: {body}")]
    Peer {
        /// HTTP status of the answer.
        status: u16,
        /// Answer body, trimmed.
        body: String,
    },
    /// The peer answered something this panel cannot read.
    #[error("the peer panel answered something unreadable: {0}")]
    BadResponse(String),
}

/// Client of one peer panel, with the grant token issued for it.
#[derive(Debug, Clone)]
pub struct PeerClient {
    base_url: String,
    token: String,
}

impl PeerClient {
    /// A client for the panel at base_url, presenting token as its grant.
    #[must_use]
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self { base_url: base_url.into().trim_end_matches('/').to_owned(), token: token.into() }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, FederationError> {
        let url = format!("{}{path}", self.base_url);
        let mut request = reqwest::Client::new()
            .request(method, &url)
            .bearer_auth(&self.token)
            .timeout(std::time::Duration::from_secs(30));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response =
            request.send().await.map_err(|e| FederationError::Unreachable(e.to_string()))?;
        let status = response.status();
        let text =
            response.text().await.map_err(|e| FederationError::Unreachable(e.to_string()))?;
        if !status.is_success() {
            return Err(FederationError::Peer {
                status: status.as_u16(),
                body: text.chars().take(512).collect(),
            });
        }
        serde_json::from_str(&text).map_err(|e| FederationError::BadResponse(e.to_string()))
    }

    /// The cached-view snapshot of the peer: its projects and stacks.
    #[instrument(skip(self))]
    pub async fn snapshot(&self) -> Result<Value, FederationError> {
        self.call(reqwest::Method::GET, "/api/v1/federation/agent/snapshot", None).await
    }

    /// Deploy or redeploy one application or compose stack on the peer.
    #[instrument(skip(self))]
    pub async fn deploy(&self, kind: &str, id: &str) -> Result<Value, FederationError> {
        let path = format!("/api/v1/federation/agent/{kind}/{id}/deploy");
        self.call(reqwest::Method::POST, &path, Some(serde_json::json!({}))).await
    }

    /// Stop (action "stop") or restart (action "restart") one stack.
    #[instrument(skip(self))]
    pub async fn restart(
        &self,
        kind: &str,
        id: &str,
        action: &str,
    ) -> Result<Value, FederationError> {
        let path = format!("/api/v1/federation/agent/{kind}/{id}/{action}");
        self.call(reqwest::Method::POST, &path, Some(serde_json::json!({}))).await
    }

    /// The recent logs of one stack on the peer.
    #[instrument(skip(self))]
    pub async fn logs(&self, kind: &str, id: &str) -> Result<Value, FederationError> {
        let path = format!("/api/v1/federation/agent/{kind}/{id}/logs");
        self.call(reqwest::Method::GET, &path, None).await
    }
}

/// Sync one peer: fetch its snapshot, cache it on its row with the sync
/// time, and clear its error. On failure the row keeps its last snapshot
///
/// and records why it failed, so the combined view can mark it stale
/// instead of pretending it is fresh. Returns the snapshot, or the error
/// after recording it.
///
/// # Errors
///
/// FederationError from the peer call (recorded on the row first), or a
/// database error wrapped as BadResponse text.
#[instrument(skip(db, token), fields(peer_id = %peer_id))]
pub async fn sync_peer(
    db: &DatabaseConnection,
    peer_id: &str,
    base_url: &str,
    token: &str,
) -> Result<Value, FederationError> {
    let client = PeerClient::new(base_url, token);
    let now = chrono::Utc::now().timestamp();
    match client.snapshot().await {
        Ok(snapshot) => {
            let mut active: federation_peer::ActiveModel =
                federation_peer::Entity::find_by_id(peer_id)
                    .one(db)
                    .await
                    .map_err(|e| {
                        FederationError::BadResponse(format!("the peer row could not be read: {e}"))
                    })?
                    .ok_or_else(|| {
                        FederationError::BadResponse(format!("peer {peer_id} not found"))
                    })?
                    .into();
            active.snapshot = Set(Some(snapshot.clone()));
            active.last_sync_at = Set(Some(now));
            active.last_sync_error = Set(None);
            active.updated_at = Set(now);
            active.update(db).await.map_err(|e| {
                FederationError::BadResponse(format!("the peer row could not be written: {e}"))
            })?;
            Ok(snapshot)
        }
        Err(error) => {
            let _ = federation_peer::Entity::update_many()
                .col_expr(
                    federation_peer::Column::LastSyncError,
                    sea_orm::sea_query::Expr::value(error.to_string()),
                )
                .col_expr(federation_peer::Column::UpdatedAt, sea_orm::sea_query::Expr::value(now))
                .filter(federation_peer::Column::Id.eq(peer_id))
                .exec(db)
                .await;
            Err(error)
        }
    }
}
