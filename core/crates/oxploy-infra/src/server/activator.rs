//! Scale-to-zero activator state and the edge cache (P21.S06, MSH-012/013).
//!
//! The activator sits on the request path of a sleeping service: the first
//! request wakes it and is held, a flood beyond the waiting cap gets a
//! retryable 503 instead of a hang, and an idle service is stopped by the
//! tick the panel runs. The edge cache keeps cacheable responses (decided
//! in oxploy-domain) in memory per application and serves them while the
//! origin is down. The HTTP proxy that uses this state lives in
//! oxploy-api, where the routes are.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use oxploy_domain::mesh::{
    ActivatorAdmission, ScaleToZeroConfig, activator_admit, cache_entry_fresh, should_scale_to_zero,
};

/// One cached response of the edge cache.
#[derive(Debug, Clone)]
pub struct CacheEntry {
    /// HTTP status of the cached response.
    pub status: u16,
    /// Content-Type, where the origin sent one.
    pub content_type: Option<String>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// When it was stored, seconds since the epoch.
    pub stored_at: i64,
    /// Seconds it stays fresh.
    pub ttl_secs: i64,
}

#[derive(Debug, Default)]
struct AppState {
    awake: bool,
    waking: bool,
    last_request_at: Option<i64>,
    waiting: usize,
    cache: HashMap<String, CacheEntry>,
    cache_bytes: usize,
}

/// Live activator state for every application of this panel process.
///
/// In-memory by design: it mirrors what the containers are doing right now,
/// and a panel restart simply re-learns it from the next request.
#[derive(Debug, Default)]
pub struct ActivatorRegistry {
    apps: Mutex<HashMap<String, AppState>>,
    holds: Mutex<HashMap<String, Vec<tokio::sync::oneshot::Sender<()>>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl ActivatorRegistry {
    fn global() -> &'static Arc<Self> {
        static GLOBAL: OnceLock<Arc<ActivatorRegistry>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Self::default()))
    }

    /// The registry of this panel process.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        Arc::clone(Self::global())
    }

    /// Whether the service is believed awake.
    #[must_use]
    pub fn is_awake(&self, application_id: &str) -> bool {
        lock(&self.apps).get(application_id).is_some_and(|s| s.awake)
    }

    /// Decide a request for a service, taking a waiting slot where the
    /// service is asleep. The caller that got Hold must release the slot
    /// with release_wait when the wake settles (success or timeout).
    #[must_use]
    pub fn admit(&self, application_id: &str, config: &ScaleToZeroConfig) -> ActivatorAdmission {
        let mut apps = lock(&self.apps);
        let state = apps.entry(application_id.to_owned()).or_default();
        let admission = activator_admit(state.awake, state.waiting, config.max_waiting);
        if admission == ActivatorAdmission::Hold {
            state.waiting += 1;
        }
        drop(apps);
        admission
    }

    /// Give back a waiting slot taken by admit.
    pub fn release_wait(&self, application_id: &str) {
        let mut apps = lock(&self.apps);
        if let Some(state) = apps.get_mut(application_id) {
            state.waiting = state.waiting.saturating_sub(1);
        }
        drop(apps);
    }

    /// Register a waiter for the wake of a service: the returned future
    /// resolves when mark_awake runs. Several requests may wait at once.
    pub async fn wait_for_wake(&self, application_id: &str, timeout: Duration) -> bool {
        let (tx, rx) = tokio::sync::oneshot::channel();
        lock(&self.holds).entry(application_id.to_owned()).or_default().push(tx);
        if matches!(tokio::time::timeout(timeout, rx).await, Ok(Ok(()))) {
            return true;
        }
        // Timed out: forget our sender so mark_awake does not try it.
        {
            let mut holds = lock(&self.holds);
            if let Some(waiters) = holds.get_mut(application_id) {
                waiters.retain(|tx| !tx.is_closed());
            }
        }
        false
    }

    /// Claim the wake of a sleeping service: true for the first caller,
    /// false while another request is already waking it.
    pub fn try_begin_wake(&self, application_id: &str) -> bool {
        let mut apps = lock(&self.apps);
        let claimed = {
            let state = apps.entry(application_id.to_owned()).or_default();
            if state.waking {
                false
            } else {
                state.waking = true;
                true
            }
        };
        drop(apps);
        claimed
    }

    /// Give up a wake claim without marking the service awake (wake failed).
    pub fn end_wake(&self, application_id: &str) {
        let mut apps = lock(&self.apps);
        if let Some(state) = apps.get_mut(application_id) {
            state.waking = false;
        }
        drop(apps);
    }

    /// Mark a service awake: note the request, release every waiter.
    pub fn mark_awake(&self, application_id: &str, now: i64) {
        {
            let mut apps = lock(&self.apps);
            let state = apps.entry(application_id.to_owned()).or_default();
            state.awake = true;
            state.waking = false;
            state.last_request_at = Some(now);
            drop(apps);
        }
        let waiters = { lock(&self.holds).remove(application_id).unwrap_or_default() };
        for tx in waiters {
            let _ = tx.send(());
        }
    }

    /// Mark a service stopped (slept or stopped by hand): the next request
    /// wakes it again.
    pub fn mark_asleep(&self, application_id: &str) {
        let mut apps = lock(&self.apps);
        if let Some(state) = apps.get_mut(application_id) {
            state.awake = false;
        }
        drop(apps);
    }

    /// Note a proxied request: the idle clock restarts here.
    pub fn note_request(&self, application_id: &str, now: i64) {
        let mut apps = lock(&self.apps);
        let state = apps.entry(application_id.to_owned()).or_default();
        state.awake = true;
        state.last_request_at = Some(now);
        drop(apps);
    }

    /// Whether the service has been idle long enough to stop.
    #[must_use]
    pub fn idle_due(&self, application_id: &str, config: &ScaleToZeroConfig, now: i64) -> bool {
        let last = {
            let apps = lock(&self.apps);
            apps.get(application_id).and_then(|s| if s.awake { s.last_request_at } else { None })
        };
        should_scale_to_zero(last, now, config.idle_timeout_secs)
    }

    /// A fresh cached response for a key, where one is still fresh.
    #[must_use]
    pub fn cache_get(&self, application_id: &str, key: &str, now: i64) -> Option<CacheEntry> {
        let entry = {
            let apps = lock(&self.apps);
            apps.get(application_id)?.cache.get(key)?.clone()
        };
        cache_entry_fresh(entry.stored_at, entry.ttl_secs, now).then_some(entry)
    }

    /// Any cached response for a key, fresh or stale: the edge serves stale
    /// while the origin is down, and says so in its headers.
    #[must_use]
    pub fn cache_get_stale(&self, application_id: &str, key: &str) -> Option<CacheEntry> {
        let apps = lock(&self.apps);
        apps.get(application_id)?.cache.get(key).cloned()
    }

    /// Store a response in the edge cache, evicting oldest entries until
    /// the per-application byte cap holds. A response larger than the cap
    /// is not stored.
    pub fn cache_put(&self, application_id: &str, key: &str, entry: CacheEntry, max_bytes: usize) {
        let entry_len = entry.body.len();
        if entry_len > max_bytes {
            return;
        }
        let mut apps = lock(&self.apps);
        let state = apps.entry(application_id.to_owned()).or_default();
        if let Some(old) = state.cache.insert(key.to_owned(), entry) {
            state.cache_bytes = state.cache_bytes.saturating_sub(old.body.len());
        }
        state.cache_bytes += entry_len;
        while state.cache_bytes > max_bytes {
            let oldest =
                state.cache.iter().min_by_key(|(_, e)| e.stored_at).map(|(k, _)| k.clone());
            let Some(oldest) = oldest else { break };
            if let Some(evicted) = state.cache.remove(&oldest) {
                state.cache_bytes = state.cache_bytes.saturating_sub(evicted.body.len());
            }
        }
        drop(apps);
    }

    /// Bytes currently held in the edge cache of one application.
    #[must_use]
    pub fn cache_bytes(&self, application_id: &str) -> usize {
        lock(&self.apps).get(application_id).map_or(0, |s| s.cache_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(body: &[u8], stored_at: i64) -> CacheEntry {
        CacheEntry {
            status: 200,
            content_type: Some("text/css".into()),
            body: body.to_vec(),
            stored_at,
            ttl_secs: 60,
        }
    }

    #[test]
    fn admission_holds_then_overloads_and_cache_evicts() {
        let registry = ActivatorRegistry::default();
        let config =
            ScaleToZeroConfig { idle_timeout_secs: 10, max_waiting: 2, wake_timeout_secs: 5 };
        assert_eq!(registry.admit("app", &config), ActivatorAdmission::Hold);
        assert_eq!(registry.admit("app", &config), ActivatorAdmission::Hold);
        assert_eq!(registry.admit("app", &config), ActivatorAdmission::Overloaded);
        registry.release_wait("app");
        assert_eq!(registry.admit("app", &config), ActivatorAdmission::Hold);
        registry.mark_awake("app", 100);
        assert_eq!(registry.admit("app", &config), ActivatorAdmission::ProxyNow);
        assert!(registry.idle_due("app", &config, 110));
        assert!(!registry.idle_due("app", &config, 109));

        registry.cache_put("app", "/a.css", entry(b"aaaa", 100), 6);
        registry.cache_put("app", "/b.css", entry(b"bbbb", 101), 6);
        assert!(registry.cache_get("app", "/a.css", 102).is_none(), "oldest evicted");
        assert!(registry.cache_get("app", "/b.css", 150).is_some());
        assert!(registry.cache_get("app", "/b.css", 200).is_none(), "stale is not fresh");
        assert!(registry.cache_get_stale("app", "/b.css").is_some());
    }

    #[tokio::test]
    async fn waiters_are_released_by_mark_awake() {
        let registry = Arc::new(ActivatorRegistry::default());
        let waiting = Arc::clone(&registry);
        let task =
            tokio::spawn(async move { waiting.wait_for_wake("app", Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        registry.mark_awake("app", 1);
        assert!(task.await.expect("waiter task"));
    }
}
