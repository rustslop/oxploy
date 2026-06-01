//! WebSocket connection rate limiting.
//!
//! Limits concurrent WebSocket connections per IP address to prevent abuse.
//! The default limit is 10 concurrent connections per IP, configurable at
//! construction time.
//!
//! IP extraction follows the same strategy as the HTTP rate limiter
//! (`tower_governor::key_extractor::SmartIpKeyExtractor`): reads
//! `x-forwarded-for` / `x-real-ip` headers first (for reverse proxy
//! compatibility), then falls back to the socket peer address.
//!
//! The [`WsConnectionTracker`] is stored in [`AppState`](crate::state::AppState)
//! and checked via the [`WsConnectionGuard`] extractor in each WebSocket handler
//! before the upgrade proceeds.
//!
//! Keep-alive ping at 45-second intervals is handled directly inside each WS
//! handler loop (see `ws.rs`, `PING_INTERVAL_SECS`).
//!
//! Maps to: Dokploy has no equivalent rate limiter; this is an Oxploy hardening
//! measure. The keep-alive ping interval is documented in `docs/api-reference.md`
//! section 5.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use tokio::sync::Mutex;

use crate::state::AppState;

/// Default maximum concurrent WebSocket connections per IP.
const DEFAULT_MAX_CONNECTIONS_PER_IP: usize = 10;

// ---------------------------------------------------------------------------
// IP extraction
// ---------------------------------------------------------------------------

/// Extract the client IP from request headers, falling back to the peer
/// address provided by Axum's `ConnectInfo`.
///
/// Priority:
/// 1. `x-forwarded-for` — first entry (leftmost) is the client.
/// 2. `x-real-ip` — common single-IP header set by Traefik / Nginx.
/// 3. `ConnectInfo<SocketAddr>` — Axum extension set from the TCP peer.
/// 4. `"unknown"` — fallback when no IP information is available.
pub fn extract_client_ip(parts: &Parts) -> String {
    // 1. X-Forwarded-For (first entry, leftmost = client)
    if let Some(xff) = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff.split(',').next() {
            let trimmed = first.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }

    // 2. X-Real-IP
    if let Some(rip) = parts.headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let trimmed = rip.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }

    // 3. ConnectInfo (peer socket address)
    if let Some(ci) = parts.extensions.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>() {
        return ci.0.ip().to_string();
    }

    // 4. Fallback
    "unknown".to_owned()
}

// ---------------------------------------------------------------------------
// Connection tracker
// ---------------------------------------------------------------------------

/// Thread-safe tracker for concurrent WebSocket connections per IP.
///
/// Maintains an `HashMap<IP, count>` behind a `Mutex`. Each WS upgrade
/// increments the count; the returned [`ConnectionGuard`] decrements it
/// on drop (i.e., when the WebSocket closes).
#[derive(Debug, Clone)]
pub struct WsConnectionTracker {
    inner: Arc<Mutex<HashMap<String, usize>>>,
    max_per_ip: usize,
}

impl WsConnectionTracker {
    /// Create a new tracker with the default limit (10 concurrent connections per IP).
    #[must_use]
    pub fn new() -> Self {
        Self::with_max(DEFAULT_MAX_CONNECTIONS_PER_IP)
    }

    /// Create a new tracker with a custom limit.
    #[must_use]
    pub fn with_max(max_per_ip: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            max_per_ip,
        }
    }

    /// Attempt to acquire a connection slot for the given IP.
    ///
    /// Returns `Ok(guard)` if the connection is allowed. The guard
    /// automatically decrements the count when dropped.
    ///
    /// Returns `Err(())` if the IP has reached the concurrent connection limit.
    pub async fn acquire(&self, ip: &str) -> Result<ConnectionGuard, ()> {
        let mut map = self.inner.lock().await;
        let current = *map.get(ip).unwrap_or(&0);
        if current >= self.max_per_ip {
            return Err(());
        }
        map.insert(ip.to_owned(), current + 1);
        Ok(ConnectionGuard {
            tracker: self.inner.clone(),
            ip: ip.to_owned(),
        })
    }

    /// Get the current number of connections for a given IP (for diagnostics).
    pub async fn count_for_ip(&self, ip: &str) -> usize {
        let map = self.inner.lock().await;
        *map.get(ip).unwrap_or(&0)
    }

    /// Get the configured maximum connections per IP.
    #[must_use]
    pub fn max_per_ip(&self) -> usize {
        self.max_per_ip
    }
}

impl Default for WsConnectionTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// RAII guard that decrements the connection count when dropped.
///
/// Stored in the WebSocket handler's task; when the task ends (WS closes),
/// the guard is dropped and the slot is released.
#[derive(Debug)]
pub struct ConnectionGuard {
    tracker: Arc<Mutex<HashMap<String, usize>>>,
    ip: String,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        // Spawn a tokio task to release the lock asynchronously.
        // We cannot hold the Mutex across an .await in a synchronous Drop.
        let tracker = self.tracker.clone();
        let ip = self.ip.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let handle = tokio::runtime::Handle::current();
            handle.spawn(async move {
                let mut map = tracker.lock().await;
                if let Some(count) = map.get_mut(&ip) {
                    if *count > 0 {
                        *count -= 1;
                    }
                    if *count == 0 {
                        map.remove(&ip);
                    }
                }
            });
        }));
    }
}

// ---------------------------------------------------------------------------
// Axum extractor
// ---------------------------------------------------------------------------

/// Axum extractor that enforces per-IP WebSocket connection limits.
///
/// Place this extractor **before** `WebSocketUpgrade` in handler signatures:
///
/// ```rust,ignore
/// pub async fn my_ws_handler(
///     guard: WsConnectionGuard,
///     ws: WebSocketUpgrade,
///     State(state): State<AppState>,
///     // ...
/// ) -> impl IntoResponse {
///     ws.on_upgrade(move |socket| {
///         // `_guard` must be moved into the upgrade future to keep it alive.
///         let _guard = guard.0;
///         handle_ws(socket, state)
///     })
/// }
/// ```
///
/// If the IP has exceeded its concurrent connection limit, the extractor
/// returns HTTP 429 Too Many Requests.
#[derive(Debug)]
pub struct WsConnectionGuard(pub ConnectionGuard);

impl FromRequestParts<AppState> for WsConnectionGuard {
    type Rejection = axum::http::StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let ip = extract_client_ip(parts);
        let tracker = state.ws_tracker.clone();
        async move {
            match tracker.acquire(&ip).await {
                Ok(guard) => {
                    let current = tracker.count_for_ip(&ip).await;
                    let max = tracker.max_per_ip();
                    tracing::debug!(
                        ip = ip.as_str(),
                        current,
                        max,
                        "WebSocket connection allowed"
                    );
                    Ok(WsConnectionGuard(guard))
                }
                Err(()) => {
                    let max = tracker.max_per_ip();
                    tracing::warn!(
                        ip = ip.as_str(),
                        max,
                        "WebSocket connection rejected: IP exceeded concurrent connection limit"
                    );
                    Err(StatusCode::TOO_MANY_REQUESTS)
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_tracker_acquire_release() {
        let tracker = WsConnectionTracker::with_max(2);

        let g1 = tracker.acquire("1.2.3.4").await.unwrap();
        let g2 = tracker.acquire("1.2.3.4").await.unwrap();

        assert_eq!(tracker.count_for_ip("1.2.3.4").await, 2);

        // Third connection should be rejected
        assert!(tracker.acquire("1.2.3.4").await.is_err());

        // Different IP should succeed
        assert!(tracker.acquire("5.6.7.8").await.is_ok());

        // Drop one guard — need to yield so the async drop task runs
        drop(g1);
        tokio::task::yield_now().await;

        assert_eq!(tracker.count_for_ip("1.2.3.4").await, 1);

        // Should now be able to acquire again
        let g3 = tracker.acquire("1.2.3.4").await.unwrap();

        drop(g2);
        tokio::task::yield_now().await;
        assert_eq!(tracker.count_for_ip("1.2.3.4").await, 1);

        drop(g3);
        tokio::task::yield_now().await;
        assert_eq!(tracker.count_for_ip("1.2.3.4").await, 0);
    }

    #[tokio::test]
    async fn test_tracker_default_limit() {
        let tracker = WsConnectionTracker::new();
        assert_eq!(tracker.max_per_ip(), DEFAULT_MAX_CONNECTIONS_PER_IP);
    }

    #[tokio::test]
    async fn test_tracker_independent_ips() {
        let tracker = WsConnectionTracker::with_max(1);

        let g1 = tracker.acquire("1.1.1.1").await.unwrap();
        let g2 = tracker.acquire("2.2.2.2").await.unwrap();
        let g3 = tracker.acquire("3.3.3.3").await.unwrap();

        assert_eq!(tracker.count_for_ip("1.1.1.1").await, 1);
        assert_eq!(tracker.count_for_ip("2.2.2.2").await, 1);
        assert_eq!(tracker.count_for_ip("3.3.3.3").await, 1);

        // Each IP is at its limit
        assert!(tracker.acquire("1.1.1.1").await.is_err());
        assert!(tracker.acquire("2.2.2.2").await.is_err());
        assert!(tracker.acquire("3.3.3.3").await.is_err());

        // Release one and retry
        drop(g1);
        tokio::task::yield_now().await;
        assert!(tracker.acquire("1.1.1.1").await.is_ok());

        drop(g2);
        drop(g3);
    }

    #[tokio::test]
    async fn test_tracker_guard_cleanup_removes_zero_entries() {
        let tracker = WsConnectionTracker::with_max(5);

        let g = tracker.acquire("10.0.0.1").await.unwrap();
        assert_eq!(tracker.count_for_ip("10.0.0.1").await, 1);

        drop(g);
        tokio::task::yield_now().await;

        // Count should be 0 and the entry should be removed
        assert_eq!(tracker.count_for_ip("10.0.0.1").await, 0);
    }

    #[tokio::test]
    async fn test_tracker_multiple_acquire_release_cycle() {
        let tracker = WsConnectionTracker::with_max(3);

        // Fill up
        let g1 = tracker.acquire("192.168.1.1").await.unwrap();
        let g2 = tracker.acquire("192.168.1.1").await.unwrap();
        let g3 = tracker.acquire("192.168.1.1").await.unwrap();
        assert!(tracker.acquire("192.168.1.1").await.is_err());

        // Release all
        drop(g1);
        drop(g2);
        drop(g3);
        tokio::task::yield_now().await;

        assert_eq!(tracker.count_for_ip("192.168.1.1").await, 0);

        // Should be able to acquire again
        let _g4 = tracker.acquire("192.168.1.1").await.unwrap();
    }

    #[test]
    fn test_extract_client_ip_xff() {
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "1.2.3.4, 5.6.7.8")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "1.2.3.4");
    }

    #[test]
    fn test_extract_client_ip_xff_single() {
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "10.0.0.1")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "10.0.0.1");
    }

    #[test]
    fn test_extract_client_ip_real_ip() {
        let req = axum::http::Request::builder()
            .header("x-real-ip", "9.8.7.6")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "9.8.7.6");
    }

    #[test]
    fn test_extract_client_ip_xff_priority() {
        // X-Forwarded-For should take priority over X-Real-IP
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "1.1.1.1")
            .header("x-real-ip", "2.2.2.2")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "1.1.1.1");
    }

    #[test]
    fn test_extract_client_ip_fallback_unknown() {
        let req = axum::http::Request::builder().body(()).unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "unknown");
    }

    #[test]
    fn test_extract_client_ip_xff_trims_whitespace() {
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "  1.2.3.4  , 5.6.7.8")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "1.2.3.4");
    }

    #[test]
    fn test_extract_client_ip_real_ip_trims_whitespace() {
        let req = axum::http::Request::builder()
            .header("x-real-ip", "  9.8.7.6  ")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "9.8.7.6");
    }

    #[test]
    fn test_extract_client_ip_empty_xff_falls_through() {
        // Empty X-Forwarded-For should fall through to X-Real-IP
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "")
            .header("x-real-ip", "3.3.3.3")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "3.3.3.3");
    }

    #[test]
    fn test_extract_client_ip_xff_with_ipv6() {
        let req = axum::http::Request::builder()
            .header("x-forwarded-for", "2001:db8::1, ::1")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert_eq!(extract_client_ip(&parts), "2001:db8::1");
    }

    #[tokio::test]
    async fn test_tracker_concurrent_access() {
        let tracker = Arc::new(WsConnectionTracker::with_max(5));
        let mut handles = Vec::new();

        // Spawn 10 concurrent tasks all trying to acquire from the same IP
        // Return the guard to keep it alive until collected
        for _ in 0..10 {
            let t = tracker.clone();
            handles.push(tokio::spawn(async move {
                t.acquire("10.0.0.1").await.ok()
            }));
        }

        let guards: Vec<_> = futures_util::future::join_all(handles)
            .await
            .into_iter()
            .filter_map(|r| r.ok().flatten())
            .collect();

        // Only 5 should have succeeded (max_per_ip = 5)
        assert_eq!(guards.len(), 5, "only 5 of 10 concurrent requests should succeed");

        // All slots should be full now
        assert!(tracker.acquire("10.0.0.1").await.is_err());

        // Drop one guard and verify we can acquire again
        drop(guards);
        tokio::task::yield_now().await;
        assert!(tracker.acquire("10.0.0.1").await.is_ok());
    }

    #[tokio::test]
    async fn test_tracker_high_volume_acquire_release() {
        let tracker = WsConnectionTracker::with_max(3);

        // Rapidly acquire and release in a loop
        for _ in 0..100 {
            let g = tracker.acquire("172.16.0.1").await.unwrap();
            drop(g);
            tokio::task::yield_now().await;
        }

        // Should still be at 0 after all drops
        assert_eq!(tracker.count_for_ip("172.16.0.1").await, 0);
    }
}
