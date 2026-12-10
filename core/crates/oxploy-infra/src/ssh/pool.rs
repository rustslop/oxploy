//! Per-server SSH connection pool with idle expiry, active health checks,
//! multi-hop jump-host chaining (EXE-013, EXE-014) and SSH carried through the
//! Cloudflare Tunnel of a server (DNS-008).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use sea_orm::DatabaseConnection;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, watch};
use tracing::instrument;

use crate::db::services::core::find_server_by_id;
use crate::db::services::infra::find_ssh_key_by_id;
use crate::error::InfraError;
use crate::server::context::is_local_server_id;
use crate::ssh::SshClient;

/// Default idle TTL before an unused pooled SSH connection is closed.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Maximum number of intermediate jump hosts permitted in a single server chain.
pub const MAX_JUMP_HOPS: usize = 8;

/// Maximum interval between background idle-reaper sweeps.
const MAX_REAP_INTERVAL: Duration = Duration::from_secs(30);

/// Minimum interval between background idle-reaper sweeps.
const MIN_REAP_INTERVAL: Duration = Duration::from_secs(1);

/// How the SSH of a hop is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshRoute {
    /// To the address of the hop, directly or through the jump hosts of its chain.
    Direct,
    /// Through the Cloudflare Tunnel whose public hostname carries the SSH of
    /// the hop: `cloudflared access ssh` runs on the panel host and its stdio
    /// is the connection (DNS-008). A hop with this route is reached from the
    /// panel itself, whatever jump hosts it names.
    CloudflareTunnel {
        /// The public hostname of the tunnel that carries the SSH of the hop.
        hostname: String,
    },
}

impl SshRoute {
    /// The route of a server whose `cloudflare_tunnel_ssh_hostname` is `hostname`.
    #[must_use]
    pub fn of_tunnel_hostname(hostname: Option<&str>) -> Self {
        hostname.filter(|hostname| !hostname.is_empty()).map_or(Self::Direct, |hostname| {
            Self::CloudflareTunnel { hostname: hostname.to_owned() }
        })
    }
}

/// Resolved SSH connection parameters for a single hop in a direct or jump-host chain.
#[derive(Clone)]
pub struct SshHopSpec {
    /// Server identifier (pool key).
    pub server_id: String,
    /// Hostname or IP address to dial.
    pub host: String,
    /// SSH TCP port.
    pub port: u16,
    /// How the hop is reached.
    pub route: SshRoute,
    /// SSH login username.
    pub username: String,
    /// Decrypted OpenSSH private key material.
    pub private_key: String,
    /// Path to the TOFU `known_hosts` file.
    pub known_hosts_path: PathBuf,
}

impl std::fmt::Debug for SshHopSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshHopSpec")
            .field("server_id", &self.server_id)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("route", &self.route)
            .field("known_hosts_path", &self.known_hosts_path)
            .finish_non_exhaustive()
    }
}

/// Non-secret fingerprint of one hop; any change invalidates the cached session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HopFingerprint {
    server_id: String,
    host: String,
    port: u16,
    username: String,
    key_sha256: [u8; 32],
    known_hosts_path: PathBuf,
    route: SshRoute,
}

impl HopFingerprint {
    fn from_spec(spec: &SshHopSpec) -> Self {
        let digest = Sha256::digest(spec.private_key.as_bytes());
        let mut key_sha256 = [0u8; 32];
        key_sha256.copy_from_slice(&digest);
        Self {
            server_id: spec.server_id.clone(),
            host: spec.host.clone(),
            port: spec.port,
            username: spec.username.clone(),
            key_sha256,
            known_hosts_path: spec.known_hosts_path.clone(),
            route: spec.route.clone(),
        }
    }
}

struct PooledEntry {
    client: Arc<SshClient>,
    fingerprint: Vec<HopFingerprint>,
    jump_chain_ids: Vec<String>,
    last_used: Instant,
}

type Slot = Arc<AsyncMutex<Option<PooledEntry>>>;

/// Point-in-time counters for an [`SshPool`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SshPoolStats {
    /// Number of currently cached connections across all servers.
    pub active_connections: usize,
    /// Total SSH sessions newly opened by this pool.
    pub connections_opened: u64,
    /// Total acquires served by reusing an existing pooled session.
    pub connections_reused: u64,
    /// Total cached sessions evicted due to a failed health check or closed transport.
    pub health_evictions: u64,
    /// Total cached sessions evicted after exceeding the idle timeout.
    pub idle_evictions: u64,
}

/// Per-server multiplexed SSH connection pool with idle expiry and health checks.
pub struct SshPool {
    slots: StdMutex<HashMap<String, Slot>>,
    idle_timeout: Duration,
    last_sweep: StdMutex<Instant>,
    connections_opened: AtomicU64,
    connections_reused: AtomicU64,
    health_evictions: AtomicU64,
    idle_evictions: AtomicU64,
}

impl std::fmt::Debug for SshPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let slot_count = self.slots.lock().unwrap_or_else(|e| e.into_inner()).len();
        f.debug_struct("SshPool")
            .field("idle_timeout", &self.idle_timeout)
            .field("slot_count", &slot_count)
            .field("connections_opened", &self.connections_opened.load(Ordering::Relaxed))
            .field("connections_reused", &self.connections_reused.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// Process-wide SSH pool used by `ServerContext::resolve` and remote handlers.
static GLOBAL_SSH_POOL: OnceLock<SshPool> = OnceLock::new();

impl SshPool {
    /// Return the process-wide SSH connection pool.
    ///
    /// Idle expiry defaults to [`DEFAULT_IDLE_TIMEOUT`] and can be overridden
    /// with `OXPLOY_SSH_POOL_IDLE_SECS`.
    #[must_use]
    pub fn global() -> &'static Self {
        GLOBAL_SSH_POOL.get_or_init(|| {
            let idle_timeout = std::env::var("OXPLOY_SSH_POOL_IDLE_SECS")
                .ok()
                .and_then(|raw| raw.parse::<u64>().ok())
                .filter(|&secs| secs > 0)
                .map_or(DEFAULT_IDLE_TIMEOUT, Duration::from_secs);
            Self::new(idle_timeout)
        })
    }

    /// Construct an isolated SSH pool with a custom idle expiry timeout.
    #[must_use]
    pub fn new(idle_timeout: Duration) -> Self {
        Self {
            slots: StdMutex::new(HashMap::new()),
            idle_timeout,
            last_sweep: StdMutex::new(Instant::now()),
            connections_opened: AtomicU64::new(0),
            connections_reused: AtomicU64::new(0),
            health_evictions: AtomicU64::new(0),
            idle_evictions: AtomicU64::new(0),
        }
    }

    /// Configured idle expiry duration for this pool.
    #[must_use]
    pub fn idle_timeout(&self) -> Duration {
        self.idle_timeout
    }

    fn reap_interval(&self) -> Duration {
        let half = self.idle_timeout / 2;
        half.clamp(MIN_REAP_INTERVAL, MAX_REAP_INTERVAL)
    }

    /// Snapshot current pool statistics.
    #[must_use]
    pub fn stats(&self) -> SshPoolStats {
        let slots: Vec<Slot> = {
            let map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            map.values().cloned().collect()
        };
        let mut active_connections = 0;
        for slot in slots {
            if let Ok(guard) = slot.try_lock()
                && guard.is_some()
            {
                active_connections += 1;
            }
        }
        SshPoolStats {
            active_connections,
            connections_opened: self.connections_opened.load(Ordering::Relaxed),
            connections_reused: self.connections_reused.load(Ordering::Relaxed),
            health_evictions: self.health_evictions.load(Ordering::Relaxed),
            idle_evictions: self.idle_evictions.load(Ordering::Relaxed),
        }
    }

    fn slot_for(&self, server_id: &str) -> Slot {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(server_id.to_owned()).or_insert_with(|| Arc::new(AsyncMutex::new(None))),
        )
    }

    /// Resolve `server_id` (and any configured `jump_server_id` ancestors) from
    /// `db` and return a healthy, pooled SSH connection.
    #[instrument(skip(self, db, known_hosts_path), fields(server_id = %server_id))]
    pub async fn acquire_for_server(
        &self,
        db: &DatabaseConnection,
        server_id: &str,
        known_hosts_path: &Path,
    ) -> Result<Arc<SshClient>, InfraError> {
        let chain = resolve_hop_chain(db, server_id, known_hosts_path).await?;
        self.acquire_chain(&chain).await
    }

    /// A session to `server_id`, through its jump hosts, that no pool holds
    /// and nobody shares: the session of this call alone, which its caller
    /// disconnects.
    ///
    /// It proves what a pooled session cannot, that the server lets Oxploy in
    /// now, as a session that was open before a change of `sshd` stays open
    /// whatever the change (SRV-008). The jump hosts of the chain come from
    /// the pool, as any session does; the last hop is dialed.
    #[instrument(skip(self, db, known_hosts_path), fields(server_id = %server_id))]
    pub async fn connect_unpooled_for_server(
        &self,
        db: &DatabaseConnection,
        server_id: &str,
        known_hosts_path: &Path,
    ) -> Result<SshClient, InfraError> {
        let chain = resolve_hop_chain(db, server_id, known_hosts_path).await?;
        let target = chain.last().ok_or_else(|| {
            InfraError::OperationFailed("SSH hop chain cannot be empty".to_owned())
        })?;
        let parent_chain = &chain[..chain.len() - 1];
        let jump_client = if parent_chain.is_empty() {
            None
        } else {
            Some(self.acquire_chain(parent_chain).await?)
        };
        dial_target(target, jump_client.as_ref()).await
    }

    /// Acquire a healthy pooled SSH connection for the final hop in `chain`,
    /// tunneling through `chain[..chain.len() - 1]` when `chain.len() > 1`.
    ///
    /// A final hop whose route is [`SshRoute::CloudflareTunnel`] is reached
    /// through `cloudflared access` instead, from the panel itself.
    ///
    /// Never holds two per-server slot locks at the same time so concurrent
    /// requests across overlapping jump chains cannot deadlock.
    #[instrument(skip(self, chain), fields(hops = chain.len()))]
    pub async fn acquire_chain(&self, chain: &[SshHopSpec]) -> Result<Arc<SshClient>, InfraError> {
        let target = chain.last().ok_or_else(|| {
            InfraError::OperationFailed("SSH hop chain cannot be empty".to_owned())
        })?;

        self.maybe_opportunistic_sweep().await;

        let target_fingerprint: Vec<HopFingerprint> =
            chain.iter().map(HopFingerprint::from_spec).collect();
        let jump_chain_ids: Vec<String> =
            chain[..chain.len() - 1].iter().map(|hop| hop.server_id.clone()).collect();
        let slot = self.slot_for(&target.server_id);

        // Fast path: reuse an existing healthy pooled connection.
        if let Some(client) =
            self.try_reuse_slot(&slot, &target.server_id, &target_fingerprint).await
        {
            return Ok(client);
        }

        // Slow path: acquire any parent jump host FIRST (outside `target`'s slot
        // lock so no two slot locks are ever held concurrently), then dial.
        let parent_chain = &chain[..chain.len() - 1];
        let mut jump_client = if parent_chain.is_empty() {
            None
        } else {
            Some(Box::pin(self.acquire_chain(parent_chain)).await?)
        };

        for attempt in 0..2 {
            let mut guard = slot.lock().await;

            // Another concurrent caller may have populated the slot while we were
            // acquiring the jump host; check once before dialing.
            if let Some(existing) = guard.as_mut()
                && existing.fingerprint == target_fingerprint
                && existing.client.health_check().await
            {
                existing.last_used = Instant::now();
                let client = Arc::clone(&existing.client);
                drop(guard);
                self.connections_reused.fetch_add(1, Ordering::Relaxed);
                return Ok(client);
            }

            let dial_res = dial_target(target, jump_client.as_ref()).await;

            match dial_res {
                Ok(client) => {
                    let client = Arc::new(client);
                    let evicted = guard.replace(PooledEntry {
                        client: Arc::clone(&client),
                        fingerprint: target_fingerprint,
                        jump_chain_ids,
                        last_used: Instant::now(),
                    });
                    drop(guard);
                    if let Some(old) = evicted {
                        disconnect_if_alive(old.client).await;
                    }
                    self.connections_opened.fetch_add(1, Ordering::Relaxed);
                    return Ok(client);
                }
                Err(err) => {
                    drop(guard);
                    // If dialing through a cached jump host failed because the jump
                    // session died right before channel_open_direct_tcpip, evict the
                    // parent jump host and retry once.
                    if attempt == 0
                        && let Some(ref jump) = jump_client
                        && let Some(parent) = parent_chain.last()
                        && !jump.health_check().await
                    {
                        tracing::warn!(
                            server_id = %target.server_id,
                            jump_server_id = %parent.server_id,
                            "jump host session died while opening target channel; reconnecting jump host"
                        );
                        self.evict(&parent.server_id).await;
                        jump_client = Some(Box::pin(self.acquire_chain(parent_chain)).await?);
                        continue;
                    }
                    return Err(err);
                }
            }
        }

        Err(InfraError::ssh_msg(format!(
            "failed to establish SSH connection to server {}",
            target.server_id
        )))
    }

    async fn try_reuse_slot(
        &self,
        slot: &Slot,
        server_id: &str,
        expected_fingerprint: &[HopFingerprint],
    ) -> Option<Arc<SshClient>> {
        let mut guard = slot.lock().await;
        let stale_client = {
            let entry = guard.as_mut()?;

            if entry.fingerprint != expected_fingerprint {
                tracing::info!(
                    server_id = %server_id,
                    "SSH target or jump chain configuration changed; evicting pooled session"
                );
                guard.take().map(|e| e.client)
            } else if entry.last_used.elapsed() >= self.idle_timeout
                && Arc::strong_count(&entry.client) == 1
            {
                tracing::debug!(
                    server_id = %server_id,
                    "pooled SSH session exceeded idle timeout; evicting"
                );
                self.idle_evictions.fetch_add(1, Ordering::Relaxed);
                guard.take().map(|e| e.client)
            } else if entry.client.health_check().await {
                entry.last_used = Instant::now();
                let client = Arc::clone(&entry.client);
                drop(guard);
                self.connections_reused.fetch_add(1, Ordering::Relaxed);
                return Some(client);
            } else {
                tracing::warn!(
                    server_id = %server_id,
                    "pooled SSH session failed health check; evicting and reconnecting"
                );
                self.health_evictions.fetch_add(1, Ordering::Relaxed);
                guard.take().map(|e| e.client)
            }
        };
        drop(guard);

        if let Some(dead) = stale_client {
            disconnect_if_alive(dead).await;
        }
        None
    }

    /// Refresh the last-used timestamp for `server_id` when a caller finishes
    /// using a pooled connection (for example, `ServerContext::close`).
    #[instrument(skip(self), fields(server_id = %server_id))]
    pub async fn touch(&self, server_id: &str) {
        let slot = {
            let map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            map.get(server_id).cloned()
        };
        if let Some(slot) = slot
            && let Ok(mut guard) = slot.try_lock()
            && let Some(entry) = guard.as_mut()
        {
            entry.last_used = Instant::now();
        }
    }

    /// Evict the cached connection for `server_id` as well as any pooled
    /// connections that tunnel through `server_id` as a jump host.
    #[instrument(skip(self), fields(server_id = %server_id))]
    pub async fn evict(&self, server_id: &str) {
        let slots: Vec<(String, Slot)> = {
            let map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            map.iter().map(|(k, v)| (k.clone(), Arc::clone(v))).collect()
        };

        let mut to_disconnect = Vec::new();
        for (id, slot) in slots {
            let mut guard = slot.lock().await;
            let should_evict = guard.as_ref().is_some_and(|entry| {
                id == server_id || entry.jump_chain_ids.iter().any(|jid| jid == server_id)
            });
            if should_evict && let Some(entry) = guard.take() {
                to_disconnect.push(entry.client);
            }
        }

        for client in to_disconnect {
            disconnect_if_alive(client).await;
        }
        self.prune_empty_slots();
    }

    /// Evict all closed or idle-expired connections whose references are held
    /// solely by the pool. Returns the number of evicted connections.
    ///
    /// Runs two passes so that evicting an idle leaf connection first drops its
    /// reference to its parent jump host, allowing an otherwise idle jump host
    /// to be evicted in the second pass.
    #[instrument(skip(self))]
    pub async fn evict_idle(&self) -> usize {
        let mut evicted_total = 0;

        for _pass in 0..2 {
            let slots: Vec<Slot> = {
                let map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
                map.values().cloned().collect()
            };

            let mut to_disconnect = Vec::new();
            for slot in slots {
                let Ok(mut guard) = slot.try_lock() else {
                    continue;
                };
                let evict_reason = guard.as_ref().and_then(|entry| {
                    if entry.client.is_closed() {
                        Some(EvictReason::Closed)
                    } else if entry.last_used.elapsed() >= self.idle_timeout
                        && Arc::strong_count(&entry.client) == 1
                    {
                        Some(EvictReason::Idle)
                    } else {
                        None
                    }
                });

                if let Some(reason) = evict_reason
                    && let Some(entry) = guard.take()
                {
                    match reason {
                        EvictReason::Closed => {
                            self.health_evictions.fetch_add(1, Ordering::Relaxed);
                        }
                        EvictReason::Idle => {
                            self.idle_evictions.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    to_disconnect.push(entry.client);
                }
            }

            if to_disconnect.is_empty() {
                break;
            }
            evicted_total += to_disconnect.len();
            for client in to_disconnect {
                disconnect_if_alive(client).await;
            }
        }

        if evicted_total > 0 {
            self.prune_empty_slots();
        }
        evicted_total
    }

    /// Disconnect and evict every pooled SSH connection (used on graceful shutdown).
    #[instrument(skip(self))]
    pub async fn shutdown(&self) {
        let slots: Vec<Slot> = {
            let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, slot)| slot).collect()
        };

        let mut to_disconnect = Vec::new();
        for slot in slots {
            let mut guard = slot.lock().await;
            if let Some(entry) = guard.take() {
                to_disconnect.push(entry.client);
            }
        }

        for client in to_disconnect {
            disconnect_if_alive(client).await;
        }
    }

    /// Spawn a background task that periodically reaps idle/closed pooled SSH
    /// connections until `shutdown` signals `true`, then disconnects all
    /// remaining pooled connections.
    pub fn spawn_reaper(
        &'static self,
        mut shutdown: watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        let interval = self.reap_interval();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Skip the immediate first tick.
            ticker.tick().await;
            loop {
                tokio::select! {
                    // Cancellation safety: watch::Receiver::changed is cancel-safe.
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                    // Cancellation safety: Interval::tick is cancel-safe.
                    _ = ticker.tick() => {
                        let evicted = self.evict_idle().await;
                        if evicted > 0 {
                            tracing::debug!(evicted, "reaped idle/stale SSH connections from pool");
                        }
                    }
                }
            }
            self.shutdown().await;
        })
    }

    async fn maybe_opportunistic_sweep(&self) {
        let interval = self.reap_interval();
        let should_sweep = {
            let mut last = self.last_sweep.lock().unwrap_or_else(|e| e.into_inner());
            if last.elapsed() >= interval {
                *last = Instant::now();
                true
            } else {
                false
            }
        };
        if should_sweep {
            let _ = self.evict_idle().await;
        }
    }

    fn prune_empty_slots(&self) {
        let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, slot| {
            if Arc::strong_count(slot) > 1 {
                return true;
            }
            slot.try_lock().map_or(true, |guard| guard.is_some())
        });
    }
}

#[derive(Clone, Copy)]
enum EvictReason {
    Closed,
    Idle,
}

async fn disconnect_if_alive(client: Arc<SshClient>) {
    if !client.is_closed() {
        client.disconnect().await;
    }
}

/// Dial the final hop of a chain: through the Cloudflare Tunnel that
/// carries its SSH, through its jump host, or straight to its address.
async fn dial_target(
    target: &SshHopSpec,
    jump_client: Option<&Arc<SshClient>>,
) -> Result<SshClient, InfraError> {
    match &target.route {
        SshRoute::CloudflareTunnel { hostname } => {
            SshClient::connect_with_key_memory_via_cloudflared(
                hostname,
                &target.host,
                target.port,
                &target.username,
                &target.private_key,
                None,
                &target.known_hosts_path,
            )
            .await
        }
        SshRoute::Direct => match jump_client {
            Some(jump) => {
                SshClient::connect_with_key_memory_via_jump(
                    &target.host,
                    target.port,
                    &target.username,
                    &target.private_key,
                    None,
                    &target.known_hosts_path,
                    Arc::clone(jump),
                )
                .await
            }
            None => {
                SshClient::connect_with_key_memory(
                    &target.host,
                    target.port,
                    &target.username,
                    &target.private_key,
                    None,
                    &target.known_hosts_path,
                )
                .await
            }
        },
    }
}

/// Resolve the full hop chain `[outermost_jump, ..., target]` for `server_id`.
///
/// Rejects missing servers, missing or empty SSH keys, `"local"` as a jump host,
/// cycles, and chains deeper than [`MAX_JUMP_HOPS`].
///
/// A server whose row names the hostname of a Cloudflare Tunnel that carries
/// its SSH ends the chain there ([`SshRoute::CloudflareTunnel`], DNS-008): it
/// is reached through the tunnel, so its jump hosts and those above them are
/// not connected to.
#[instrument(skip(db, known_hosts_path), fields(server_id = %server_id))]
pub async fn resolve_hop_chain(
    db: &DatabaseConnection,
    server_id: &str,
    known_hosts_path: &Path,
) -> Result<Vec<SshHopSpec>, InfraError> {
    let mut visited = HashSet::new();
    let mut reversed_hops = Vec::new();
    let mut current_id = server_id.to_owned();

    loop {
        if !visited.insert(current_id.clone()) {
            return Err(InfraError::OperationFailed(format!(
                "jump server cycle detected involving server {current_id}"
            )));
        }
        if visited.len() > MAX_JUMP_HOPS + 1 {
            return Err(InfraError::OperationFailed(format!(
                "jump server chain exceeds maximum depth of {MAX_JUMP_HOPS}"
            )));
        }

        let server = find_server_by_id(db, &current_id)
            .await
            .map_err(|e| {
                InfraError::OperationFailed(format!("failed to load server {current_id}: {e}"))
            })?
            .ok_or_else(|| InfraError::OperationFailed(format!("server {current_id} not found")))?;

        // A server this instance gave to another is reached by that one
        // alone (SRV-022): no session is opened to it from here again.
        let transfer =
            crate::server::transfer::transfer_of(db, &current_id).await.map_err(|e| {
                InfraError::OperationFailed(format!(
                    "failed to read where server {current_id} stands between instances: {e}"
                ))
            })?;
        if let Some(transfer) =
            transfer.filter(|row| row.status == crate::server::transfer::TRANSFERRED)
        {
            let where_to = transfer.other_instance_url.as_deref().unwrap_or("another instance");
            return Err(InfraError::OperationFailed(format!(
                "server {current_id} was transferred to {where_to}: this instance no longer controls it"
            )));
        }

        let ssh_key_id = server.ssh_key_id.as_deref().ok_or_else(|| {
            InfraError::OperationFailed(format!("server {current_id} has no SSH key configured"))
        })?;

        let ssh_key = find_ssh_key_by_id(db, ssh_key_id)
            .await
            .map_err(|e| {
                InfraError::OperationFailed(format!("failed to load ssh key {ssh_key_id}: {e}"))
            })?
            .ok_or_else(|| {
                InfraError::OperationFailed(format!("ssh key {ssh_key_id} not found"))
            })?;

        if ssh_key.private_key.is_empty() {
            return Err(InfraError::ssh_msg(format!(
                "ssh key {ssh_key_id} has no private key stored"
            )));
        }

        let port = u16::try_from(server.port).unwrap_or(22);
        let route = SshRoute::of_tunnel_hostname(server.cloudflare_tunnel_ssh_hostname.as_deref());
        reversed_hops.push(SshHopSpec {
            server_id: server.server_id.clone(),
            host: server.ip_address,
            port,
            route: route.clone(),
            username: server.username,
            private_key: ssh_key.private_key,
            known_hosts_path: known_hosts_path.to_path_buf(),
        });

        if route != SshRoute::Direct {
            break;
        }

        match server.jump_server_id.filter(|s| !s.is_empty()) {
            Some(next_jump) => {
                if is_local_server_id(Some(&next_jump)) {
                    return Err(InfraError::OperationFailed(
                        "jump_server_id cannot refer to the local server".to_owned(),
                    ));
                }
                current_id = next_jump;
            }
            None => break,
        }
    }

    reversed_hops.reverse();
    Ok(reversed_hops)
}
