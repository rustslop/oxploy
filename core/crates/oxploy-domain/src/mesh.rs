//! Mesh, federation, placement and related pure logic (P21, MSH-001..014).
//!
//! Everything here is pure: address allocation, WireGuard snippet rendering,
//! service-DNS naming, federation scope and staleness decisions, the signed
//! promotion bundle, the placement planner and health-based load balancing,
//! network-policy evaluation, the scale-to-zero activator decisions and the
//! Postgres cluster failover plan. Infrastructure (applying configs through
//! a ServerContext, calling a peer panel, promoting a replica) lives in
//! oxploy-infra; this crate only decides what should happen.
//!
//! Licensing note (P21): Komodo (GPL) and Pier (AGPL) are ideas only -- no
//! code from them is used here. The design follows public behaviour and RFCs
//! (WireGuard) and our own ServerContext transport (D-04, D-05).

use std::net::Ipv4Addr;

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

// ---------------------------------------------------------------------------
// Transport kind (P21.S01, MSH-001)
// ---------------------------------------------------------------------------

/// How the panel reaches a server (D-04): SSH stays the default, the agent
/// transport is a second implementation behind ServerContext.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    /// SSH session (existing behaviour).
    Ssh,
    /// Outbound agent connection: the agent on the server dials the panel,
    /// so the server needs no inbound port.
    Agent,
}

impl TransportKind {
    /// Parse the stored value; anything unknown reads as SSH, the default.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "agent" => Self::Agent,
            _ => Self::Ssh,
        }
    }

    /// The stored value.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Agent => "agent",
        }
    }
}

// ---------------------------------------------------------------------------
// Agent transport protocol (P21.S01)
// ---------------------------------------------------------------------------

/// Version of the agent transport protocol: exec, file and Docker-stream
/// frames over the outbound connection.
pub const TRANSPORT_PROTOCOL_VERSION: u16 = 1;

/// The most bytes one frame may carry on the agent transport, so a file or a
/// Docker chunk cannot grow without bound.
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// One frame on the outbound agent connection.
///
/// Panel-to-agent frames carry a
/// request id; agent-to-panel answers carry the same id. Docker byte streams
/// ride in DockerData frames keyed by a session id, multiplexed over the same
/// connection as exec and file operations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentFrame {
    /// Panel asks the agent to run a shell command, as SSH would.
    Exec {
        /// Request id the answer carries back.
        id: String,
        /// The shell command.
        command: String,
        /// Working directory, where the request names one.
        work_dir: Option<String>,
    },
    /// Agent answers an exec.
    ExecResult {
        /// The request id.
        id: String,
        /// Exit code, or -1 when killed by a signal.
        exit_code: i32,
        /// Standard output.
        stdout: String,
        /// Standard error.
        stderr: String,
    },
    /// Panel asks for a file.
    FileRead {
        /// Request id.
        id: String,
        /// Path on the server.
        path: String,
    },
    /// Agent answers a file read, base64-armoured bytes.
    FileData {
        /// The request id.
        id: String,
        /// Base64 of the file bytes.
        data_base64: String,
    },
    /// Panel writes a file.
    FileWrite {
        /// Request id.
        id: String,
        /// Path on the server.
        path: String,
        /// Base64 of the bytes.
        data_base64: String,
    },
    /// Panel renames a file.
    FileRename {
        /// Request id.
        id: String,
        /// Source path.
        from: String,
        /// Destination path.
        to: String,
    },
    /// Panel removes a file.
    FileRemove {
        /// Request id.
        id: String,
        /// Path on the server.
        path: String,
    },
    /// Panel asks whether a path exists.
    FileExists {
        /// Request id.
        id: String,
        /// Path on the server.
        path: String,
    },
    /// Agent answers existence.
    FileExistsResult {
        /// The request id.
        id: String,
        /// Whether the path exists.
        exists: bool,
    },
    /// Agent answers a write, rename or remove.
    FileOk {
        /// The request id.
        id: String,
    },
    /// Panel opens a Docker byte stream to the daemon socket of the server.
    DockerOpen {
        /// Session id, unique per stream.
        session: String,
    },
    /// Either side sends Docker bytes for a session.
    DockerData {
        /// Session id.
        session: String,
        /// Base64 of the bytes.
        data_base64: String,
    },
    /// Either side ends a Docker session (half-close of that direction).
    DockerClose {
        /// Session id.
        session: String,
    },
    /// Agent reports an error for a request.
    Error {
        /// The request id, empty for a session-level error.
        id: String,
        /// What went wrong, without secrets.
        message: String,
    },
    /// Agent says it is alive; the panel answers nothing.
    Ping,
    /// Panel answer to a ping.
    Pong,
}

impl AgentFrame {
    /// The request or session id a frame belongs to, where it has one.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Exec { id, .. }
            | Self::ExecResult { id, .. }
            | Self::FileRead { id, .. }
            | Self::FileData { id, .. }
            | Self::FileWrite { id, .. }
            | Self::FileRename { id, .. }
            | Self::FileRemove { id, .. }
            | Self::FileExists { id, .. }
            | Self::FileExistsResult { id, .. }
            | Self::FileOk { id }
            | Self::Error { id, .. } => id,
            Self::DockerOpen { session }
            | Self::DockerData { session, .. }
            | Self::DockerClose { session } => session,
            Self::Ping | Self::Pong => "",
        }
    }

    /// Whether this frame travels from the panel to the agent.
    #[must_use]
    pub const fn is_panel_to_agent(&self) -> bool {
        matches!(
            self,
            Self::Exec { .. }
                | Self::FileRead { .. }
                | Self::FileWrite { .. }
                | Self::FileRename { .. }
                | Self::FileRemove { .. }
                | Self::FileExists { .. }
                | Self::DockerOpen { .. }
                | Self::DockerClose { .. }
                | Self::Pong
        )
    }
}

/// Why a one-time credential (onboarding key or enrollment token) cannot be
/// used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialState {
    /// Never issued, or already revoked.
    Unknown,
    /// Issued and still usable.
    Active,
    /// Its expiry has passed.
    Expired,
    /// Already used once; a second use is refused.
    Used,
}

/// Decide the state of a single-use credential. Used wins over expired: a
///
/// key that enrolled a server and then aged out reports Used, so a replay is
/// recognisable as a replay.
#[must_use]
pub fn credential_state(
    issued: bool,
    used_at: Option<i64>,
    expires_at: i64,
    now: i64,
) -> CredentialState {
    if !issued {
        return CredentialState::Unknown;
    }
    if used_at.is_some() {
        return CredentialState::Used;
    }
    if now >= expires_at {
        return CredentialState::Expired;
    }
    CredentialState::Active
}

/// Default lifetime of an onboarding key, in seconds (one hour).
pub const ONBOARDING_KEY_TTL_SECS: i64 = 3600;

/// Default lifetime of a worker enrollment token, in seconds (one hour).
pub const ENROLLMENT_TOKEN_TTL_SECS: i64 = 3600;

// ---------------------------------------------------------------------------
// WireGuard mesh addressing and config (P21.S02, MSH-004)
// ---------------------------------------------------------------------------

/// Base of the mesh address pool. Every server of a panel gets one /32 out
/// of this /16; the pool is panel-local, like a Docker network.
pub const MESH_BASE: Ipv4Addr = Ipv4Addr::new(10, 99, 0, 0);

/// The mesh subnet, as written into an interface address.
pub const MESH_PREFIX: u8 = 16;

/// The UDP port WireGuard listens on in the mesh, unless a panel chooses
/// another in its settings.
pub const MESH_LISTEN_PORT: u16 = 51820;

/// Interface name on every node, so disabling the mesh leaves nothing behind
/// under a name nobody remembers.
pub const MESH_INTERFACE: &str = "oxploy";

/// Whether an address sits inside the mesh pool.
#[must_use]
pub fn is_mesh_ip(ip: Ipv4Addr) -> bool {
    let a = u32::from(ip);
    let base = u32::from(MESH_BASE);
    a >= base && a < base + 65_536 && a != base
}

/// The /32 CIDR of one mesh address.
#[must_use]
pub fn mesh_cidr(ip: Ipv4Addr) -> String {
    format!("{ip}/32")
}

/// Allocate the lowest free mesh address above the network address. Taken
/// addresses outside the pool are ignored. None when the pool is full.
#[must_use]
pub fn allocate_mesh_ip(taken: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    let base = u32::from(MESH_BASE);
    let mut candidate = base + 1;
    while candidate < base + 65_536 {
        let ip = Ipv4Addr::from(candidate);
        if !taken.contains(&ip) {
            return Some(ip);
        }
        candidate += 1;
    }
    None
}

/// One peer of the WireGuard mesh: a server, its public key and its address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshPeer {
    /// The server this peer names.
    pub server_id: String,
    /// WireGuard public key, base64, as the server generated it.
    pub public_key: String,
    /// Mesh address of the peer.
    pub mesh_ip: Ipv4Addr,
    /// UDP endpoint other nodes dial, host:port, where the server has a
    /// reachable one. None for a node behind NAT with no known endpoint:
    /// it dials out to its peers instead (PersistentKeepalive).
    pub endpoint: Option<String>,
}

impl MeshPeer {
    /// The AllowedIPs of this peer: its own /32, so the mesh routes only to
    /// the node itself and never onward.
    #[must_use]
    pub fn allowed_ips(&self) -> String {
        mesh_cidr(self.mesh_ip)
    }
}

/// Render one WireGuard peer snippet.
///
/// Kept free of private keys by design:
/// the private key is generated on the server and never leaves it (the
/// snippet is written to the server, which assembles its own config).
#[must_use]
pub fn render_peer_snippet(peer: &MeshPeer, listen_port: u16) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("[Peer]\n");
    let _ = writeln!(out, "PublicKey = {}", peer.public_key.trim());
    let _ = writeln!(out, "AllowedIPs = {}", peer.allowed_ips());
    if let Some(endpoint) = peer.endpoint.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        let endpoint = if endpoint.contains(':') {
            endpoint.to_owned()
        } else {
            format!("{endpoint}:{listen_port}")
        };
        let _ = writeln!(out, "Endpoint = {endpoint}");
    } else {
        // A node with no reachable endpoint keeps the tunnel up by dialing
        // its peers; without keepalive the NAT mapping dies in silence.
        out.push_str("PersistentKeepalive = 25\n");
    }
    out
}

/// Render the interface head of a node's own config, minus its private key:
/// the node inserts its own key on site, so the panel never sees it.
#[must_use]
pub fn render_interface_head(mesh_ip: Ipv4Addr, listen_port: u16) -> String {
    format!("[Interface]\nAddress = {mesh_ip}/{MESH_PREFIX}\nListenPort = {listen_port}\n")
}

/// One preflight check of the WireGuard mesh on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightCheck {
    /// What was checked, in plain words.
    pub name: String,
    /// Whether it passed.
    pub ok: bool,
    /// Why it failed, where it did; empty where it passed.
    pub message: String,
}

/// What a server reported about itself for the mesh preflight (P21.S02): the
/// raw facts, which the pure check below turns into verdicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshHostFacts {
    /// A wireguard-tools binary (wg, wg-quick) is on PATH.
    pub has_wg_tools: bool,
    /// The kernel WireGuard module is available.
    pub has_kernel_module: bool,
    /// The UDP listen port is free on the host.
    pub listen_port_free: bool,
    /// The host can write /etc/wireguard.
    pub config_dir_writable: bool,
}

/// Run the mesh preflight over the facts a server reported. A failure stops
/// the setup and says why (the acceptance line of P21.S02).
#[must_use]
pub fn mesh_preflight(facts: &MeshHostFacts) -> Vec<PreflightCheck> {
    let check = |name: &str, ok: bool, message: &str| PreflightCheck {
        name: name.to_owned(),
        ok,
        message: if ok { String::new() } else { message.to_owned() },
    };
    vec![
        check(
            "wireguard tools (wg, wg-quick)",
            facts.has_wg_tools,
            "install wireguard-tools on the server (for example: apt install wireguard-tools)",
        ),
        check(
            "kernel WireGuard module",
            facts.has_kernel_module,
            "the kernel has no WireGuard module: use a kernel with CONFIG_WIREGUARD, \
             or run the mesh interface in a container instead",
        ),
        check(
            "UDP listen port free",
            facts.listen_port_free,
            "another service uses the mesh UDP port: free it, or choose another listen port",
        ),
        check(
            "writable /etc/wireguard",
            facts.config_dir_writable,
            "the agent or SSH user cannot write /etc/wireguard",
        ),
    ]
}

/// Whether every preflight check passed.
pub fn preflight_ok(checks: &[PreflightCheck]) -> bool {
    !checks.is_empty() && checks.iter().all(|c| c.ok)
}

// ---------------------------------------------------------------------------
// Service DNS across the mesh (P21.S02, MSH-005)
// ---------------------------------------------------------------------------

/// Suffix of every logical service name in the mesh.
pub const SERVICE_DNS_SUFFIX: &str = "mesh.oxploy.internal";

/// The logical name of a service: it resolves to whichever server hosts it,
/// with no public port (the mesh address of the host answers).
#[must_use]
pub fn service_logical_name(service: &str) -> String {
    format!("{}.{}", service.trim().trim_end_matches('.').to_ascii_lowercase(), SERVICE_DNS_SUFFIX)
}

/// Whether a name is a logical mesh service name for the given service.
#[must_use]
pub fn is_service_name(service: &str, candidate: &str) -> bool {
    candidate.trim().eq_ignore_ascii_case(&service_logical_name(service))
}

/// Validate a service label for the mesh: lowercase letters, digits and
/// dashes, starting with a letter or digit, at most 63 characters.
#[must_use]
pub fn is_valid_service_label(service: &str) -> bool {
    !service.is_empty()
        && service.len() <= 63
        && service.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && service.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The hosts-file line that makes a logical name resolve to a mesh address.
#[must_use]
pub fn hosts_entry(service: &str, ip: Ipv4Addr) -> String {
    format!("{ip} {}\n", service_logical_name(service))
}

/// The environment variable a deploy injects for a dependency service.
///
/// Its value is the logical name, never a node address, so a service keeps
/// working when it moves nodes. DB_HOST for a service called db.
#[must_use]
pub fn service_env_var(service: &str) -> String {
    let mut out = String::with_capacity(service.len() + 5);
    for c in service.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    out.push_str("_HOST");
    out
}

/// The (variable, value) pair injected at deploy for a mesh dependency.
#[must_use]
pub fn service_env(service: &str) -> (String, String) {
    (service_env_var(service), service_logical_name(service))
}

// ---------------------------------------------------------------------------
// Federation (P21.S03, MSH-008..010)
// ---------------------------------------------------------------------------

/// What a federated panel may do on another panel. Scopes are granted one
///
/// by one and checked at the door; a revoked grant stops everything at once
/// because the check reads the live row, not a cached copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FederationScope {
    /// Read projects, stacks and status.
    Read,
    /// Deploy and redeploy.
    Deploy,
    /// Stop and start.
    Restart,
    /// Read logs.
    Logs,
}

impl FederationScope {
    /// Parse a stored scope; None for anything else.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Self::Read),
            "deploy" => Some(Self::Deploy),
            "restart" => Some(Self::Restart),
            "logs" => Some(Self::Logs),
            _ => None,
        }
    }

    /// The stored value.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Deploy => "deploy",
            Self::Restart => "restart",
            Self::Logs => "logs",
        }
    }

    /// All scopes, in grant order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::Read, Self::Deploy, Self::Restart, Self::Logs]
    }
}

/// A scoped grant between two panels, as the deciding side holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FederationGrant {
    /// Scopes the grant carries.
    pub scopes: Vec<FederationScope>,
    /// Whether it was revoked. A revoked grant allows nothing, ever.
    pub revoked: bool,
}

impl FederationGrant {
    /// Whether the grant allows an action now.
    #[must_use]
    pub fn allows(&self, scope: FederationScope) -> bool {
        !self.revoked && self.scopes.contains(&scope)
    }
}

/// How old cached peer data may be before it is marked stale, in seconds.
///
/// Five minutes: a sync runs on demand and on a schedule, and
/// older than this the panel says so instead of showing old data as fresh.
pub const FEDERATION_STALE_SECS: i64 = 300;

/// Whether a peer snapshot is stale at the given moment.
#[must_use]
pub fn peer_is_stale(last_sync_at: Option<i64>, now: i64, stale_after_secs: i64) -> bool {
    last_sync_at.is_none_or(|at| now.saturating_sub(at) > stale_after_secs.max(0))
}

/// The stored value of a promotion bundle version.
pub const PROMOTION_BUNDLE_VERSION: u16 = 1;

/// A signed bundle that exports one server for import into a new panel (MSH-010).
///
/// The payload is the server configuration with every
/// secret removed by the exporter; the signature is HMAC-SHA256 over the
/// canonical payload bytes with the exporting panel's key, so a tampered
/// bundle is refused at import instead of silently trusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PromotionBundle {
    /// Bundle format version.
    pub version: u16,
    /// The exported server configuration (sanitized by the exporter).
    pub payload: serde_json::Value,
    /// Hex HMAC-SHA256 of the canonical payload.
    pub signature: String,
}

/// Canonical bytes of a bundle payload.
///
/// The compact JSON of the value, keys
/// in the order serde_json keeps them (sorted for objects parsed into a
/// BTreeMap-backed Value on import; the exporter signs what it serializes).
#[must_use]
pub fn promotion_payload_bytes(payload: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(payload).unwrap_or_default()
}

/// Sign a promotion payload with a panel key (hex HMAC-SHA256).
#[must_use]
fn promotion_mac(key: &[u8], bytes: &[u8]) -> Vec<u8> {
    use sha2::Digest as _;
    for candidate in [key, b"oxploy-promotion".as_slice()] {
        if let Ok(mut mac) = HmacSha256::new_from_slice(candidate) {
            mac.update(bytes);
            return mac.finalize().into_bytes().to_vec();
        }
    }
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(bytes);
    hasher.finalize().to_vec()
}

/// Sign a promotion payload with a panel key (hex HMAC-SHA256).
#[must_use]
pub fn sign_promotion_bundle(payload: serde_json::Value, key: &[u8]) -> PromotionBundle {
    let bytes = promotion_payload_bytes(&payload);
    PromotionBundle {
        version: PROMOTION_BUNDLE_VERSION,
        payload,
        signature: hex::encode(promotion_mac(key, &bytes)),
    }
}

/// Whether a bundle's signature matches the key. A wrong version is refused
/// before the signature is even looked at.
#[must_use]
pub fn verify_promotion_bundle(bundle: &PromotionBundle, key: &[u8]) -> bool {
    if bundle.version != PROMOTION_BUNDLE_VERSION {
        return false;
    }
    let bytes = promotion_payload_bytes(&bundle.payload);
    let Ok(expected) = hex::decode(&bundle.signature) else {
        return false;
    };
    promotion_mac(key, &bytes) == expected
}

// ---------------------------------------------------------------------------
// Multi-node placement (P21.S04, MSH-006, MSH-007)
// ---------------------------------------------------------------------------

/// One candidate node for a replica, as the planner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementNode {
    /// The server.
    pub server_id: String,
    /// Whether the node answered a health check just now.
    pub healthy: bool,
    /// Replicas already placed on it (by any service).
    pub running_replicas: i32,
    /// The most replicas this node may take.
    pub capacity_replicas: i32,
    /// Load-balancing weight; higher takes more replicas first.
    pub weight: i32,
}

/// One node's share of a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementAssignment {
    /// The server.
    pub server_id: String,
    /// Replicas to run there.
    pub replicas: i32,
}

/// Plan replica placement over the chosen nodes.
///
/// Healthy nodes only, richest
/// weight first, round-robin, respecting capacity. Unhealthy or full nodes
/// get nothing, and the plan says how many replicas could not be placed by
/// simply summing to less than desired -- the caller refuses a short plan
/// instead of silently running fewer replicas than asked.
#[must_use]
pub fn plan_placement(desired_replicas: i32, nodes: &[PlacementNode]) -> Vec<PlacementAssignment> {
    if desired_replicas <= 0 {
        return Vec::new();
    }
    let mut eligible: Vec<&PlacementNode> =
        nodes.iter().filter(|n| n.healthy && n.capacity_replicas > n.running_replicas).collect();
    eligible.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.server_id.cmp(&b.server_id)));
    if eligible.is_empty() {
        return Vec::new();
    }
    let mut counts: std::collections::BTreeMap<String, i32> = std::collections::BTreeMap::new();
    let mut placed = 0;
    let mut cursor = 0usize;
    while placed < desired_replicas {
        let mut progressed = false;
        for _ in 0..eligible.len() {
            if placed >= desired_replicas {
                break;
            }
            let node = eligible[cursor % eligible.len()];
            cursor += 1;
            let taken = counts.entry(node.server_id.clone()).or_insert(0);
            if node.running_replicas + *taken < node.capacity_replicas {
                *taken += 1;
                placed += 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    let mut out: Vec<PlacementAssignment> = counts
        .into_iter()
        .filter(|(_, replicas)| *replicas > 0)
        .map(|(server_id, replicas)| PlacementAssignment { server_id, replicas })
        .collect();
    out.sort_by(|a, b| a.server_id.cmp(&b.server_id));
    out
}

/// Replicas a plan actually places.
#[must_use]
pub fn placed_replicas(plan: &[PlacementAssignment]) -> i32 {
    plan.iter().map(|a| a.replicas).sum()
}

/// One replica endpoint for health-based load balancing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicaEndpoint {
    /// The server hosting the replica.
    pub server_id: String,
    /// Mesh or public address clients reach it at.
    pub address: String,
    /// Port the service listens on.
    pub port: u16,
    /// Whether its last health check passed.
    pub healthy: bool,
    /// Load-balancing weight.
    pub weight: i32,
}

/// Pick the next healthy endpoint by weighted round-robin.
///
/// Only healthy replicas are picked. cursor is the caller's rotation counter; unhealthy replicas are
/// skipped entirely, which is what sends all traffic to the survivor when a
/// node stops (the acceptance line of P21.S04).
#[must_use]
pub fn pick_endpoint(endpoints: &[ReplicaEndpoint], cursor: usize) -> Option<ReplicaEndpoint> {
    let mut expanded: Vec<&ReplicaEndpoint> = Vec::new();
    for endpoint in endpoints.iter().filter(|e| e.healthy) {
        let weight = endpoint.weight.max(1);
        for _ in 0..weight {
            expanded.push(endpoint);
        }
    }
    if expanded.is_empty() {
        return None;
    }
    Some(expanded[cursor % expanded.len()].clone())
}

// ---------------------------------------------------------------------------
// Network policies (P21.S05, MSH-011)
// ---------------------------------------------------------------------------

/// Whether a traffic rule allows or denies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetpolAction {
    /// Let the flow through.
    Allow,
    /// Block the flow.
    Deny,
}

impl NetpolAction {
    /// Parse a stored action; None for anything else.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    /// The stored value.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

/// One per-service traffic rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetpolRule {
    /// Rule id, where the store has one.
    pub id: Option<String>,
    /// The service the rule protects.
    pub service: String,
    /// Allow or deny.
    pub action: NetpolAction,
    /// Protocol: tcp, udp or any.
    pub protocol: String,
    /// Destination port, where the rule names one.
    pub port: Option<u16>,
    /// Source address or CIDR, where the rule names one.
    pub source: Option<String>,
    /// Destination address or CIDR, where the rule names one.
    pub destination: Option<String>,
}

/// One traffic flow to decide on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetpolFlow {
    /// Service the flow is headed to (or from).
    pub service: String,
    /// Protocol of the flow.
    pub protocol: String,
    /// Destination port of the flow.
    pub port: u16,
    /// Source address of the flow.
    pub source: String,
    /// Destination address of the flow.
    pub destination: String,
}

/// The verdict for one flow, with the reason: the test endpoint of P21.S05
/// explains the decision for a given flow with exactly this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetpolDecision {
    /// Whether the flow is allowed.
    pub allowed: bool,
    /// The rule that decided it, where one matched.
    pub matched_rule_id: Option<String>,
    /// Why: the denying rule, an allowing rule, or the default.
    pub reason: String,
}

/// Whether a rule matches a flow: service equal, and every dimension the
/// rule names equal (or covering) the flow.
#[must_use]
pub fn netpol_rule_matches(rule: &NetpolRule, flow: &NetpolFlow) -> bool {
    if !rule.service.eq_ignore_ascii_case(&flow.service) {
        return false;
    }
    let protocol = rule.protocol.trim().to_ascii_lowercase();
    if protocol != "any" && !protocol.is_empty() && protocol != flow.protocol.to_ascii_lowercase() {
        return false;
    }
    if let Some(port) = rule.port
        && port != flow.port
    {
        return false;
    }
    if let Some(source) = rule.source.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && !address_matches(source, &flow.source)
    {
        return false;
    }
    if let Some(destination) = rule.destination.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && !address_matches(destination, &flow.destination)
    {
        return false;
    }
    true
}

/// Whether a candidate address falls inside a rule address: an exact IP, a
/// CIDR, or (for a name) an exact case-insensitive match.
#[must_use]
pub fn address_matches(rule_address: &str, flow_address: &str) -> bool {
    let rule = rule_address.trim();
    let flow = flow_address.trim();
    if let Some((network, prefix_raw)) = rule.split_once('/') {
        let Ok(prefix) = prefix_raw.trim().parse::<u32>() else {
            return false;
        };
        let (Ok(net), Ok(candidate)) =
            (network.trim().parse::<Ipv4Addr>(), flow.parse::<Ipv4Addr>())
        else {
            return false;
        };
        if prefix > 32 {
            return false;
        }
        let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
        return u32::from(net) & mask == u32::from(candidate) & mask;
    }
    match (rule.parse::<Ipv4Addr>(), flow.parse::<Ipv4Addr>()) {
        (Ok(net), Ok(candidate)) => net == candidate,
        _ => rule.eq_ignore_ascii_case(flow),
    }
}

/// Decide a flow against a service's rules.
///
/// Deny rules win over allow rules
/// (a block is explicit), the first matching rule of the winning kind
/// decides; with no matching rule the default applies: deny when the
/// service has any rules at all (a policy that exists means default-deny
/// unless allowed), allow when it has none.
#[must_use]
pub fn evaluate_netpol(rules: &[NetpolRule], flow: &NetpolFlow) -> NetpolDecision {
    let own: Vec<&NetpolRule> =
        rules.iter().filter(|r| r.service.eq_ignore_ascii_case(&flow.service)).collect();
    for rule in own.iter().filter(|r| r.action == NetpolAction::Deny) {
        if netpol_rule_matches(rule, flow) {
            return NetpolDecision {
                allowed: false,
                matched_rule_id: rule.id.clone(),
                reason: "denied by a deny rule".to_owned(),
            };
        }
    }
    for rule in own.iter().filter(|r| r.action == NetpolAction::Allow) {
        if netpol_rule_matches(rule, flow) {
            return NetpolDecision {
                allowed: true,
                matched_rule_id: rule.id.clone(),
                reason: "allowed by an allow rule".to_owned(),
            };
        }
    }
    if own.is_empty() {
        NetpolDecision {
            allowed: true,
            matched_rule_id: None,
            reason: "no network policy for this service".to_owned(),
        }
    } else {
        NetpolDecision {
            allowed: false,
            matched_rule_id: None,
            reason: "no allow rule matched (default deny for a service with a policy)".to_owned(),
        }
    }
}

/// Whether a rule address is an IP or a CIDR the firewall can take. Names
///
/// are refused at write time: a rule that cannot be enforced must not be
/// storable (P21.S05: rules are checked at write time).
#[must_use]
pub fn is_valid_rule_address(raw: &str) -> bool {
    let value = raw.trim();
    if value.is_empty() {
        return false;
    }
    if let Some((network, prefix)) = value.split_once('/') {
        return network.trim().parse::<Ipv4Addr>().is_ok()
            && prefix.trim().parse::<u32>().is_ok_and(|p| p <= 32);
    }
    value.parse::<Ipv4Addr>().is_ok()
}

/// Validate one rule at write time: protocol is tcp, udp or any; the port,
/// where named, is a real port; addresses, where named, are IPs or CIDRs.
pub fn validate_netpol_rule(rule: &NetpolRule) -> Result<(), String> {
    let protocol = rule.protocol.trim().to_ascii_lowercase();
    if !matches!(protocol.as_str(), "tcp" | "udp" | "any") {
        return Err(format!("protocol must be tcp, udp or any: {:?}", rule.protocol));
    }
    for (field, address) in [("source", &rule.source), ("destination", &rule.destination)] {
        if let Some(address) = address.as_deref().map(str::trim).filter(|a| !a.is_empty())
            && !is_valid_rule_address(address)
        {
            return Err(format!("{field} must be an IPv4 address or CIDR: {address:?}"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Scale to zero and the activator (P21.S06, MSH-012)
// ---------------------------------------------------------------------------

/// Settings of scale-to-zero for one service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleToZeroConfig {
    /// Idle seconds after the last request before the service stops.
    pub idle_timeout_secs: i64,
    /// Requests the activator holds while the service wakes; more than this
    /// waiting at once get a retryable 503 instead of a hang.
    pub max_waiting: usize,
    /// Seconds a held request waits for the wake before a 503.
    pub wake_timeout_secs: i64,
}

impl Default for ScaleToZeroConfig {
    fn default() -> Self {
        Self { idle_timeout_secs: 600, max_waiting: 20, wake_timeout_secs: 30 }
    }
}

/// Whether an idle service should stop now.
#[must_use]
pub fn should_scale_to_zero(
    last_request_at: Option<i64>,
    now: i64,
    idle_timeout_secs: i64,
) -> bool {
    last_request_at.is_some_and(|at| now.saturating_sub(at) >= idle_timeout_secs.max(1))
}

/// What the activator does with a request for a sleeping service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivatorAdmission {
    /// The service is up: proxy at once.
    ProxyNow,
    /// Hold the request while the service wakes.
    Hold,
    /// Too many requests already wait: answer a retryable 503.
    Overloaded,
}

/// Decide admission from how many requests are already waiting.
#[must_use]
pub fn activator_admit(is_awake: bool, waiting: usize, max_waiting: usize) -> ActivatorAdmission {
    if is_awake {
        return ActivatorAdmission::ProxyNow;
    }
    if waiting >= max_waiting.max(1) {
        return ActivatorAdmission::Overloaded;
    }
    ActivatorAdmission::Hold
}

/// Whether a response may be put in the edge cache.
///
/// A GET that answered
/// 200, is not marked no-store, and either carries a max-age or is a static
/// asset by path extension. The cache is deliberately small and honest:
/// only what this says is ever served from it.
pub fn is_cacheable(method: &str, status: u16, cache_control: Option<&str>, path: &str) -> bool {
    if !method.eq_ignore_ascii_case("get") || status != 200 {
        return false;
    }
    let control = cache_control.unwrap_or_default().to_ascii_lowercase();
    if control.contains("no-store") || control.contains("no-cache") {
        return false;
    }
    if control.contains("max-age") {
        return true;
    }
    let clean = path.split('?').next().unwrap_or(path).to_ascii_lowercase();
    [
        ".css", ".js", ".mjs", ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".ico", ".woff",
        ".woff2", ".ttf", ".otf", ".txt", ".xml", ".json", ".map",
    ]
    .iter()
    .any(|ext| clean.ends_with(ext))
}

/// How long a cached entry may be served, in seconds.
///
/// Its max-age where the
/// origin gave one, else the static default of an hour.
#[must_use]
pub fn cache_ttl_secs(cache_control: Option<&str>) -> i64 {
    if let Some(control) = cache_control {
        for part in control.split(',') {
            let part = part.trim().to_ascii_lowercase();
            if let Some(raw) = part.strip_prefix("max-age=")
                && let Ok(value) = raw.trim().trim_matches('"').parse::<i64>()
            {
                return value.max(0);
            }
        }
    }
    3600
}

/// Whether a cached entry is still fresh at the given moment.
#[must_use]
pub fn cache_entry_fresh(stored_at: i64, ttl_secs: i64, now: i64) -> bool {
    now.saturating_sub(stored_at) < ttl_secs.max(0)
}

// ---------------------------------------------------------------------------
// Postgres clusters and failover (P21.S07, MSH-014, Experimental)
// ---------------------------------------------------------------------------

/// Role of one member of a Postgres cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PgRole {
    /// Accepts writes.
    Primary,
    /// Follows the primary by streaming replication.
    Replica,
    /// Not a member right now (rewinding, or fenced off after a failover).
    Fenced,
    /// Role unknown: the node could not be asked.
    Unknown,
}

impl PgRole {
    /// Parse a stored role; unknown values read as Unknown, never guessed.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "primary" => Self::Primary,
            "replica" => Self::Replica,
            "fenced" => Self::Fenced,
            _ => Self::Unknown,
        }
    }

    /// The stored value.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Replica => "replica",
            Self::Fenced => "fenced",
            Self::Unknown => "unknown",
        }
    }
}

/// How a cluster fails over (P21.S07): manual first, automatic behind a
/// setting, because an automatic promotion can lose writes and split the
/// brain if the old primary is merely partitioned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailoverMode {
    /// An operator promotes a replica by hand.
    Manual,
    /// A replica is promoted automatically when the primary stops answering.
    Automatic,
}

impl FailoverMode {
    /// Parse a stored mode; anything else reads as Manual, the safe default.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "automatic" => Self::Automatic,
            _ => Self::Manual,
        }
    }

    /// The stored value.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Manual => "manual",
        }
    }
}

/// One member of a Postgres cluster, as the failover planner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgMember {
    /// The database service of this member.
    pub database_id: String,
    /// The server it runs on.
    pub server_id: String,
    /// Its replication role.
    pub role: PgRole,
    /// Whether the node answered just now.
    pub reachable: bool,
    /// Bytes the primary had that this replica has not replayed; 0 is caught
    /// up. This is the write-loss estimate on promotion, stated plainly.
    pub replay_lag_bytes: u64,
}

/// The plan of one failover: who promotes, what happens to the old primary,
/// and what it may cost. Naming the data-loss risk plainly is part of the
///
/// step (P21.S07) and of the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverPlan {
    /// The replica to promote.
    pub promote_database_id: String,
    /// The old primary, fenced so it accepts no writes until it rejoins as
    /// a replica.
    pub demote_database_id: Option<String>,
    /// Writes the promotion may lose: the replay lag of the chosen replica.
    pub estimated_lost_writes: u64,
    /// The risk, in one sentence, for the UI and the audit log.
    pub risk_text: String,
}

/// The plain data-loss sentence every failover surfaces.
#[must_use]
pub fn failover_risk_text(estimated_lost_writes: u64) -> String {
    if estimated_lost_writes == 0 {
        "No write loss is expected: the replica had replayed everything. \
         Writes made after the last replay can still be lost if the primary \
         was partitioned rather than dead."
            .to_owned()
    } else {
        format!(
            "Up to {estimated_lost_writes} bytes of writes the primary accepted may be \
             lost: the replica had not replayed them when the primary went away."
        )
    }
}

/// Plan a manual failover to a chosen replica. Refused (None) when the
///
/// target is not a reachable replica: promoting a fenced, unknown or
/// already-primary member would split the brain.
#[must_use]
pub fn plan_failover(members: &[PgMember], target_database_id: &str) -> Option<FailoverPlan> {
    let target = members.iter().find(|m| m.database_id == target_database_id)?;
    if target.role != PgRole::Replica || !target.reachable {
        return None;
    }
    let old_primary =
        members.iter().find(|m| m.role == PgRole::Primary && m.database_id != target_database_id);
    let risk_text = if old_primary.is_some_and(|m| !m.reachable) {
        let mut text = if target.replay_lag_bytes == 0 {
            "Write loss cannot be measured while the old primary is unreachable: the replica had replayed everything it received."
                .to_owned()
        } else {
            format!(
                "Up to {} bytes of writes the primary accepted may be lost: the replica had not replayed them when the primary went away.",
                target.replay_lag_bytes
            )
        };
        text.push_str(
            " The old primary did not answer, so it could not be fenced and the loss cannot be measured fully; writes the replica never received may also be lost.",
        );
        text
    } else {
        failover_risk_text(target.replay_lag_bytes)
    };
    Some(FailoverPlan {
        promote_database_id: target.database_id.clone(),
        demote_database_id: old_primary.map(|m| m.database_id.clone()),
        estimated_lost_writes: target.replay_lag_bytes,
        risk_text,
    })
}

/// Choose the best replica to promote automatically: reachable, smallest
/// replay lag. None when no replica can take over.
#[must_use]
pub fn choose_failover_target(members: &[PgMember]) -> Option<String> {
    members
        .iter()
        .filter(|m| m.role == PgRole::Replica && m.reachable)
        .min_by_key(|m| m.replay_lag_bytes)
        .map(|m| m.database_id.clone())
}

/// Whether automatic failover may act: mode automatic, and the primary is
/// unreachable (partitioned primaries are the risk the manual default
/// exists for; the promote path fences the old primary first).
#[must_use]
pub fn automatic_failover_due(mode: FailoverMode, members: &[PgMember]) -> bool {
    if mode != FailoverMode::Automatic {
        return false;
    }
    let primary_down = members.iter().filter(|m| m.role == PgRole::Primary).all(|m| !m.reachable);
    primary_down && choose_failover_target(members).is_some()
}

/// The status line of a cluster, Experimental wording included (P21.S07:
/// ours stays Experimental until a failure-injection suite passes).
pub const PG_CLUSTER_EXPERIMENTAL_NOTE: &str = "Experimental: multi-node Postgres replication. A failover can lose \
     writes the old primary accepted but the replica had not replayed; the \
     estimate is shown before you confirm.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_kind_parses_and_defaults_to_ssh() {
        assert_eq!(TransportKind::parse("agent"), TransportKind::Agent);
        assert_eq!(TransportKind::parse("SSH"), TransportKind::Ssh);
        assert_eq!(TransportKind::parse("carrier-pigeon"), TransportKind::Ssh);
        assert_eq!(TransportKind::Agent.as_str(), "agent");
    }

    #[test]
    fn agent_frames_round_trip_and_carry_ids() {
        let frames = [
            AgentFrame::Exec { id: "1".into(), command: "true".into(), work_dir: None },
            AgentFrame::ExecResult {
                id: "1".into(),
                exit_code: 0,
                stdout: "o".into(),
                stderr: String::new(),
            },
            AgentFrame::DockerData { session: "s1".into(), data_base64: "AA==".into() },
            AgentFrame::Ping,
        ];
        for frame in &frames {
            let text = serde_json::to_string(frame).unwrap_or_default();
            let back: AgentFrame = serde_json::from_str(&text).unwrap_or(AgentFrame::Ping);
            assert_eq!(&back, frame);
        }
        assert_eq!(frames[0].id(), "1");
        assert_eq!(frames[2].id(), "s1");
        assert!(frames[0].is_panel_to_agent());
        assert!(!frames[1].is_panel_to_agent());
    }

    #[test]
    fn single_use_credential_states() {
        assert_eq!(credential_state(false, None, 100, 0), CredentialState::Unknown);
        assert_eq!(credential_state(true, None, 100, 50), CredentialState::Active);
        assert_eq!(credential_state(true, None, 100, 100), CredentialState::Expired);
        assert_eq!(credential_state(true, Some(10), 100, 500), CredentialState::Used);
    }

    #[test]
    fn mesh_addresses_allocate_lowest_free() {
        assert_eq!(allocate_mesh_ip(&[]), Some(Ipv4Addr::new(10, 99, 0, 1)));
        assert_eq!(
            allocate_mesh_ip(&[Ipv4Addr::new(10, 99, 0, 1), Ipv4Addr::new(8, 8, 8, 8)]),
            Some(Ipv4Addr::new(10, 99, 0, 2))
        );
        assert!(is_mesh_ip(Ipv4Addr::new(10, 99, 7, 7)));
        assert!(!is_mesh_ip(Ipv4Addr::new(10, 99, 0, 0)));
        assert!(!is_mesh_ip(Ipv4Addr::new(10, 98, 0, 1)));
        assert_eq!(mesh_cidr(Ipv4Addr::new(10, 99, 0, 3)), "10.99.0.3/32");
    }

    #[test]
    fn peer_snippets_never_carry_a_private_key() {
        let peer = MeshPeer {
            server_id: "s1".into(),
            public_key: "PUBKEY".into(),
            mesh_ip: Ipv4Addr::new(10, 99, 0, 2),
            endpoint: Some("203.0.113.7".into()),
        };
        let snippet = render_peer_snippet(&peer, MESH_LISTEN_PORT);
        assert!(snippet.contains("PublicKey = PUBKEY"));
        assert!(snippet.contains("AllowedIPs = 10.99.0.2/32"));
        assert!(snippet.contains("Endpoint = 203.0.113.7:51820"));
        assert!(!snippet.contains("PrivateKey"));
        let nat_peer = MeshPeer { endpoint: None, ..peer };
        assert!(
            render_peer_snippet(&nat_peer, MESH_LISTEN_PORT).contains("PersistentKeepalive = 25")
        );
        let head = render_interface_head(peer.mesh_ip, MESH_LISTEN_PORT);
        assert!(head.contains("Address = 10.99.0.2/16"));
        assert!(!head.contains("PrivateKey"));
    }

    #[test]
    fn preflight_names_every_missing_piece() {
        let facts = MeshHostFacts {
            has_wg_tools: false,
            has_kernel_module: true,
            listen_port_free: true,
            config_dir_writable: true,
        };
        let checks = mesh_preflight(&facts);
        assert!(!preflight_ok(&checks));
        assert!(
            checks
                .iter()
                .find(|c| !c.ok)
                .is_some_and(|failed| failed.message.contains("wireguard-tools"))
        );
        let good = MeshHostFacts { has_wg_tools: true, ..facts };
        assert!(preflight_ok(&mesh_preflight(&good)));
    }

    #[test]
    fn service_dns_names_and_env() {
        assert_eq!(service_logical_name("Db"), "db.mesh.oxploy.internal");
        assert!(is_service_name("db", "DB.mesh.oxploy.internal"));
        assert_eq!(
            service_env("my-db"),
            ("MY_DB_HOST".into(), "my-db.mesh.oxploy.internal".into())
        );
        assert_eq!(
            hosts_entry("db", Ipv4Addr::new(10, 99, 0, 4)),
            "10.99.0.4 db.mesh.oxploy.internal\n"
        );
        assert!(is_valid_service_label("my-db2"));
        assert!(!is_valid_service_label("-db"));
        assert!(!is_valid_service_label("has space"));
    }

    #[test]
    fn federation_scopes_staleness_and_bundle() {
        let grant = FederationGrant { scopes: vec![FederationScope::Read], revoked: false };
        assert!(grant.allows(FederationScope::Read));
        assert!(!grant.allows(FederationScope::Deploy));
        let revoked = FederationGrant { revoked: true, ..grant };
        assert!(!revoked.allows(FederationScope::Read));
        assert!(peer_is_stale(None, 100, FEDERATION_STALE_SECS));
        assert!(!peer_is_stale(Some(100), 200, FEDERATION_STALE_SECS));
        assert!(peer_is_stale(Some(100), 100 + FEDERATION_STALE_SECS + 1, FEDERATION_STALE_SECS));

        let payload = serde_json::json!({"server": {"name": "node-b", "meshIp": "10.99.0.2"}});
        let bundle = sign_promotion_bundle(payload, b"panel-key");
        assert!(verify_promotion_bundle(&bundle, b"panel-key"));
        assert!(!verify_promotion_bundle(&bundle, b"other-key"));
        let tampered =
            PromotionBundle { payload: serde_json::json!({"server": {"name": "evil"}}), ..bundle };
        assert!(!verify_promotion_bundle(&tampered, b"panel-key"));
    }

    #[test]
    fn placement_skips_unhealthy_and_full_nodes() {
        let nodes = vec![
            PlacementNode {
                server_id: "a".into(),
                healthy: true,
                running_replicas: 0,
                capacity_replicas: 4,
                weight: 10,
            },
            PlacementNode {
                server_id: "b".into(),
                healthy: false,
                running_replicas: 0,
                capacity_replicas: 4,
                weight: 10,
            },
            PlacementNode {
                server_id: "c".into(),
                healthy: true,
                running_replicas: 4,
                capacity_replicas: 4,
                weight: 10,
            },
        ];
        let plan = plan_placement(3, &nodes);
        assert_eq!(plan, vec![PlacementAssignment { server_id: "a".into(), replicas: 3 }]);
        let two = vec![
            PlacementNode {
                server_id: "a".into(),
                healthy: true,
                running_replicas: 0,
                capacity_replicas: 4,
                weight: 10,
            },
            PlacementNode {
                server_id: "b".into(),
                healthy: true,
                running_replicas: 0,
                capacity_replicas: 4,
                weight: 10,
            },
        ];
        let plan = plan_placement(3, &two);
        assert_eq!(placed_replicas(&plan), 3);
        assert_eq!(plan.iter().map(|a| a.replicas).sum::<i32>(), 3);
        assert!(plan.iter().all(|a| a.replicas >= 1));
    }

    #[test]
    fn load_balancing_skips_unhealthy_replicas() {
        let endpoints = vec![
            ReplicaEndpoint {
                server_id: "a".into(),
                address: "10.99.0.1".into(),
                port: 8080,
                healthy: false,
                weight: 1,
            },
            ReplicaEndpoint {
                server_id: "b".into(),
                address: "10.99.0.2".into(),
                port: 8080,
                healthy: true,
                weight: 1,
            },
        ];
        for cursor in 0..5 {
            assert_eq!(
                pick_endpoint(&endpoints, cursor).map(|e| e.server_id).as_deref(),
                Some("b")
            );
        }
        assert!(pick_endpoint(&endpoints[..1], 0).is_none());
    }

    #[test]
    fn netpol_deny_wins_and_default_denies_with_a_policy() {
        let rules = vec![
            NetpolRule {
                id: Some("allow-web".into()),
                service: "web".into(),
                action: NetpolAction::Allow,
                protocol: "tcp".into(),
                port: Some(80),
                source: Some("10.99.0.0/16".into()),
                destination: None,
            },
            NetpolRule {
                id: Some("deny-bad".into()),
                service: "web".into(),
                action: NetpolAction::Deny,
                protocol: "any".into(),
                port: None,
                source: Some("10.99.0.9".into()),
                destination: None,
            },
        ];
        let flow = NetpolFlow {
            service: "web".into(),
            protocol: "tcp".into(),
            port: 80,
            source: "10.99.0.5".into(),
            destination: "10.99.0.2".into(),
        };
        let decision = evaluate_netpol(&rules, &flow);
        assert!(decision.allowed, "mesh allow: {decision:?}");
        let bad = NetpolFlow { source: "10.99.0.9".into(), ..flow.clone() };
        let decision = evaluate_netpol(&rules, &bad);
        assert!(!decision.allowed);
        assert_eq!(decision.matched_rule_id.as_deref(), Some("deny-bad"));
        let other_port = NetpolFlow { port: 443, ..flow.clone() };
        assert!(!evaluate_netpol(&rules, &other_port).allowed);
        let no_policy = evaluate_netpol(&[], &flow);
        assert!(no_policy.allowed);
    }

    #[test]
    fn netpol_validation_refuses_unenforceable_rules() {
        let good = NetpolRule {
            id: None,
            service: "web".into(),
            action: NetpolAction::Allow,
            protocol: "tcp".into(),
            port: Some(80),
            source: Some("10.99.0.0/16".into()),
            destination: None,
        };
        assert!(validate_netpol_rule(&good).is_ok());
        let named = NetpolRule { source: Some("some-host".into()), ..good.clone() };
        assert!(validate_netpol_rule(&named).is_err());
        let bad_proto = NetpolRule { protocol: "smoke-signal".into(), ..good };
        assert!(validate_netpol_rule(&bad_proto).is_err());
    }

    #[test]
    fn activator_and_cache_decisions() {
        assert!(should_scale_to_zero(Some(0), 600, 600));
        assert!(!should_scale_to_zero(Some(0), 599, 600));
        assert!(!should_scale_to_zero(None, 10_000, 600));
        assert_eq!(activator_admit(true, 99, 20), ActivatorAdmission::ProxyNow);
        assert_eq!(activator_admit(false, 0, 20), ActivatorAdmission::Hold);
        assert_eq!(activator_admit(false, 20, 20), ActivatorAdmission::Overloaded);
        assert!(is_cacheable("GET", 200, None, "/static/app.css"));
        assert!(is_cacheable("GET", 200, Some("public, max-age=60"), "/page"));
        assert!(!is_cacheable("POST", 200, Some("max-age=60"), "/page"));
        assert!(!is_cacheable("GET", 200, Some("no-store, max-age=60"), "/app.css"));
        assert!(!is_cacheable("GET", 500, None, "/app.css"));
        assert_eq!(cache_ttl_secs(Some("public, max-age=42")), 42);
        assert_eq!(cache_ttl_secs(None), 3600);
        assert!(cache_entry_fresh(100, 50, 149));
        assert!(!cache_entry_fresh(100, 50, 150));
    }

    #[test]
    fn failover_plan_names_the_loss_and_refuses_bad_targets() {
        let members = vec![
            PgMember {
                database_id: "pg1".into(),
                server_id: "a".into(),
                role: PgRole::Primary,
                reachable: false,
                replay_lag_bytes: 0,
            },
            PgMember {
                database_id: "pg2".into(),
                server_id: "b".into(),
                role: PgRole::Replica,
                reachable: true,
                replay_lag_bytes: 4096,
            },
            PgMember {
                database_id: "pg3".into(),
                server_id: "c".into(),
                role: PgRole::Replica,
                reachable: true,
                replay_lag_bytes: 0,
            },
        ];
        let plan = plan_failover(&members, "pg2");
        assert_eq!(plan.as_ref().map(|p| p.estimated_lost_writes), Some(4096));
        assert_eq!(plan.as_ref().and_then(|p| p.demote_database_id.as_deref()), Some("pg1"));
        assert!(plan.as_ref().is_some_and(|p| p.risk_text.contains("4096")));
        assert!(plan.as_ref().is_some_and(|p| p.risk_text.contains("old primary did not answer")
            && p.risk_text.contains("may also be lost")));
        assert!(plan_failover(&members, "pg1").is_none());
        assert_eq!(choose_failover_target(&members).as_deref(), Some("pg3"));
        assert!(automatic_failover_due(FailoverMode::Automatic, &members));
        assert!(!automatic_failover_due(FailoverMode::Manual, &members));
    }

    #[test]
    fn failover_with_an_unreachable_primary_does_not_promise_zero_loss() {
        let members = vec![
            PgMember {
                database_id: "pg1".into(),
                server_id: "a".into(),
                role: PgRole::Primary,
                reachable: false,
                replay_lag_bytes: u64::MAX,
            },
            PgMember {
                database_id: "pg2".into(),
                server_id: "b".into(),
                role: PgRole::Replica,
                reachable: true,
                replay_lag_bytes: 0,
            },
        ];
        let plan = plan_failover(&members, "pg2");
        assert!(plan.as_ref().is_some_and(|p| p.risk_text.contains("cannot be measured")));
        assert!(plan.as_ref().is_some_and(|p| p.risk_text.contains("may also be lost")));
        assert!(plan.as_ref().is_some_and(|p| !p.risk_text.contains("No write loss is expected")));
    }
}
