//! Per-IP WebSocket connection limiting (P18.S01, from P00.S07).
//!
//! Taken from the implementation branch's ws_rate_limit.rs (P00.S07, our
//! own code) and hardened for master:
//!
//! - The client address comes from crate::extractors::extract_client_ip,
//!   which believes X-Forwarded-For / X-Real-IP only from a loopback or
//!   private peer (or when no peer is known, as in in-process tests). The
//!   branch version trusted those headers from any peer, so a client could
//!   rotate a forged header per connection and never reach a per-IP limit.
//! - The counter is a std::sync::Mutex, so dropping a guard releases its
//!   slot synchronously. The branch version spawned a task from Drop to
//!   take its Tokio mutex, which raced the next acquire.
//!
//! WsConnectionGuard is an extractor placed before WebSocketUpgrade in
//! each WebSocket handler; the handler moves it into the upgrade future,
//! so the slot is held for the life of the socket and released when it
//! closes. Over the limit the extractor answers 429 before any upgrade.
//! The limit is per IP, so one address behind which many users sit (a NAT,
//! a corporate proxy) shares ten sockets; that is a deliberate, documented
//! bound (docs/status/threat-model.md), not a per-user quota.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;

use crate::state::AppState;

/// Default maximum concurrent WebSocket connections per client IP.
const DEFAULT_MAX_CONNECTIONS_PER_IP: usize = 10;

/// The client address a WebSocket upgrade is counted under.
///
/// Delegates to crate::extractors::extract_client_ip: the TCP peer,
/// unless that peer is a loopback or private proxy (or absent, in tests),
/// in which case the forwarded address it names is believed. "unknown"
/// only when neither is known, which shares one bucket.
#[must_use]
pub fn extract_client_ip(parts: &Parts) -> String {
    crate::extractors::extract_client_ip(parts)
        .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
}

/// Thread-safe count of live WebSocket connections by client IP.
///
/// Incremented by WsConnectionTracker::acquire at upgrade, decremented
/// by the returned guard's Drop. The lock is held only for the count
/// itself, never across an await.
#[derive(Debug, Clone)]
pub struct WsConnectionTracker {
    inner: Arc<Mutex<HashMap<String, usize>>>,
    max_per_ip: usize,
}

impl WsConnectionTracker {
    /// A tracker with the default limit (10 per IP).
    #[must_use]
    pub fn new() -> Self {
        Self::with_max(DEFAULT_MAX_CONNECTIONS_PER_IP)
    }

    /// A tracker with a custom per-IP limit.
    #[must_use]
    pub fn with_max(max_per_ip: usize) -> Self {
        Self { inner: Arc::new(Mutex::new(HashMap::new())), max_per_ip }
    }

    /// Take a slot for `ip`, or `None` when `ip` is already at the limit.
    ///
    /// The guard releases the slot on drop, synchronously. The lock is
    /// released before the guard is built, so no count lock outlives
    /// the check.
    pub fn acquire(&self, ip: &str) -> Option<ConnectionGuard> {
        let taken = {
            let mut map = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let current = *map.get(ip).unwrap_or(&0);
            if current >= self.max_per_ip {
                false
            } else {
                map.insert(ip.to_owned(), current + 1);
                true
            }
        };
        taken.then(|| ConnectionGuard { tracker: Arc::clone(&self.inner), ip: ip.to_owned() })
    }

    /// Live connections counted for `ip` (diagnostics and tests).
    #[must_use]
    pub fn count_for_ip(&self, ip: &str) -> usize {
        *self.inner.lock().unwrap_or_else(PoisonError::into_inner).get(ip).unwrap_or(&0)
    }

    /// The configured per-IP limit.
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

/// RAII slot in a WsConnectionTracker; dropping it frees the slot.
#[derive(Debug)]
pub struct ConnectionGuard {
    tracker: Arc<Mutex<HashMap<String, usize>>>,
    ip: String,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut map = self.tracker.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = map.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// Extractor enforcing the per-IP WebSocket limit before an upgrade.
///
/// Move the guard into the on_upgrade future so the slot lives as long
/// as the socket. Over the limit this answers 429 Too Many Requests.
///
/// The guard also carries the TCP peer address (the same one
/// `crate::ws::PeerAddress` extracts for the REST terminal routes),
/// so a terminal handler whose other extractors already fill its
/// signature needs no second extractor for the address its
/// allow-list check reads.
#[derive(Debug)]
pub struct WsConnectionGuard {
    /// The address of the TCP connection, where the server knows it.
    pub peer: Option<IpAddr>,
    /// The connection slot; held for the socket's life, released on drop.
    pub slot: ConnectionGuard,
}

impl FromRequestParts<AppState> for WsConnectionGuard {
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let ip = extract_client_ip(parts);
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|ci| ci.0.ip());
        let tracker = state.ws_tracker.clone();
        async move {
            if let Some(guard) = tracker.acquire(&ip) {
                tracing::debug!(ip = %ip, max = tracker.max_per_ip(), "WebSocket connection allowed");
                Ok(Self { peer, slot: guard })
            } else {
                tracing::warn!(ip = %ip, max = tracker.max_per_ip(), "WebSocket connection rejected: IP at its concurrent connection limit");
                Err(StatusCode::TOO_MANY_REQUESTS)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    fn parts_with_peer(peer: IpAddr) -> Parts {
        let req = Request::builder().body(()).expect("request builds");
        let (mut parts, ()) = req.into_parts();
        parts.extensions.insert(ConnectInfo(SocketAddr::new(peer, 40000)));
        parts
    }

    fn parts_with(headers: &[(&str, &str)], peer: Option<IpAddr>) -> Parts {
        let mut builder = Request::builder();
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let req = builder.body(()).expect("request builds");
        let (mut parts, ()) = req.into_parts();
        if let Some(peer) = peer {
            parts.extensions.insert(ConnectInfo(SocketAddr::new(peer, 40000)));
        }
        parts
    }

    #[test]
    fn security_ws_tracker_default_limit_is_ten() {
        assert_eq!(WsConnectionTracker::new().max_per_ip(), DEFAULT_MAX_CONNECTIONS_PER_IP);
        assert_eq!(DEFAULT_MAX_CONNECTIONS_PER_IP, 10);
    }

    #[test]
    fn security_ws_tracker_acquire_release() {
        let tracker = WsConnectionTracker::with_max(2);
        let g1 = tracker.acquire("1.2.3.4").expect("first slot");
        let g2 = tracker.acquire("1.2.3.4").expect("second slot");
        assert_eq!(tracker.count_for_ip("1.2.3.4"), 2);
        assert!(tracker.acquire("1.2.3.4").is_none(), "third connection is refused");
        assert!(tracker.acquire("5.6.7.8").is_some(), "another IP has its own slots");
        drop(g1);
        assert_eq!(tracker.count_for_ip("1.2.3.4"), 1, "drop releases synchronously");
        let _g3 = tracker.acquire("1.2.3.4").expect("slot free again");
        drop(g2);
        assert_eq!(tracker.count_for_ip("1.2.3.4"), 1);
    }

    #[test]
    fn security_ws_tracker_independent_ips() {
        let tracker = WsConnectionTracker::with_max(1);
        let _g1 = tracker.acquire("1.1.1.1").expect("slot");
        let _g2 = tracker.acquire("2.2.2.2").expect("slot");
        let _g3 = tracker.acquire("3.3.3.3").expect("slot");
        for ip in ["1.1.1.1", "2.2.2.2", "3.3.3.3"] {
            assert!(tracker.acquire(ip).is_none(), "{ip} is at its limit");
        }
    }

    #[test]
    fn security_ws_tracker_guard_cleanup_removes_zero_entries() {
        let tracker = WsConnectionTracker::with_max(5);
        let guard = tracker.acquire("10.0.0.1").expect("slot");
        assert_eq!(tracker.count_for_ip("10.0.0.1"), 1);
        drop(guard);
        assert_eq!(tracker.count_for_ip("10.0.0.1"), 0);
        assert_eq!(tracker.inner.lock().expect("lock").len(), 0, "no zero entries are kept");
    }

    #[test]
    fn security_ws_tracker_multiple_cycles() {
        let tracker = WsConnectionTracker::with_max(3);
        for _ in 0..100 {
            let guard = tracker.acquire("172.16.0.1").expect("slot each cycle");
            drop(guard);
        }
        assert_eq!(tracker.count_for_ip("172.16.0.1"), 0);
        let _g = tracker.acquire("172.16.0.1").expect("still usable");
    }

    #[tokio::test]
    async fn security_ws_tracker_concurrent_access() {
        let tracker = Arc::new(WsConnectionTracker::with_max(5));
        let mut handles = Vec::new();
        for _ in 0..10 {
            let tracker = Arc::clone(&tracker);
            handles.push(tokio::spawn(async move { tracker.acquire("10.0.0.1") }));
        }
        let guards: Vec<_> = futures_util::future::join_all(handles)
            .await
            .into_iter()
            .filter_map(|r| r.ok().flatten())
            .collect();
        assert_eq!(guards.len(), 5, "only five of ten concurrent acquires succeed");
        assert!(tracker.acquire("10.0.0.1").is_none());
        drop(guards);
        assert!(tracker.acquire("10.0.0.1").is_some(), "all slots free after drop");
    }

    #[test]
    fn security_ws_extract_ip_public_peer_ignores_forwarded_headers() {
        let peer: IpAddr = "203.0.113.9".parse().expect("ip");
        let parts =
            parts_with(&[("x-forwarded-for", "1.2.3.4"), ("x-real-ip", "5.6.7.8")], Some(peer));
        assert_eq!(extract_client_ip(&parts), "203.0.113.9");
    }

    #[test]
    fn security_ws_extract_ip_trusted_peer_forwarded_is_believed() {
        let peer: IpAddr = "127.0.0.1".parse().expect("ip");
        let parts = parts_with(&[("x-forwarded-for", "1.2.3.4, 10.0.0.2")], Some(peer));
        assert_eq!(extract_client_ip(&parts), "1.2.3.4");
    }

    #[test]
    fn security_ws_extract_ip_trusted_peer_real_ip_fallback() {
        let peer: IpAddr = "192.168.1.10".parse().expect("ip");
        let parts = parts_with(&[("x-real-ip", "9.8.7.6")], Some(peer));
        assert_eq!(extract_client_ip(&parts), "9.8.7.6");
    }

    #[test]
    fn security_ws_extract_ip_peer_without_headers() {
        let peer: IpAddr = "2001:db8::1".parse().expect("ip");
        assert_eq!(extract_client_ip(&parts_with_peer(peer)), "2001:db8::1");
    }

    #[test]
    fn security_ws_extract_ip_unknown_without_peer_or_headers() {
        let parts = parts_with(&[], None);
        assert_eq!(extract_client_ip(&parts), "unknown");
    }

    #[test]
    fn security_ws_extract_ip_forwarded_without_peer_in_tests() {
        let parts = parts_with(&[("x-forwarded-for", "  1.2.3.4 , 5.6.7.8")], None);
        assert_eq!(extract_client_ip(&parts), "1.2.3.4");
    }

    #[test]
    fn security_ws_extract_ip_spoofed_xff_shares_the_peer_bucket() {
        let tracker = WsConnectionTracker::with_max(1);
        let peer_sock: IpAddr = "203.0.113.9".parse().expect("ip");
        let first = parts_with(&[("x-forwarded-for", "1.1.1.1")], Some(peer_sock));
        let second = parts_with(&[("x-forwarded-for", "2.2.2.2")], Some(peer_sock));
        let _g = tracker.acquire(&extract_client_ip(&first)).expect("first slot");
        assert!(tracker.acquire(&extract_client_ip(&second)).is_none());
    }
}
