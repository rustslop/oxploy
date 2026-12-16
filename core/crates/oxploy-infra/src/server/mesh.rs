//! WireGuard mesh and service DNS on a server (P21.S02, MSH-004/005).
//!
//! The panel allocates addresses and renders peer snippets (oxploy-domain);
//! this module applies them through a ServerContext: keys are generated on
//! the server and never leave it, the assembled config is written to
//! /etc/wireguard, and wg-quick brings the interface up. Disabling the mesh
//! removes every config it wrote. Service DNS holds logical names in a
//! managed block of /etc/hosts, so a container (and the host) resolves a
//! service by name to whichever node hosts it.

use std::net::Ipv4Addr;
use std::path::Path;

use oxploy_domain::mesh::{
    MESH_INTERFACE, MeshHostFacts, MeshPeer, PreflightCheck, hosts_entry, mesh_preflight,
    render_interface_head, render_peer_snippet,
};
use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;
use crate::server::context::FileApi;

/// Directory of every mesh file on a server.
pub const WIREGUARD_DIR: &str = "/etc/wireguard";
/// The assembled interface config.
pub const CONF_PATH: &str = "/etc/wireguard/oxploy.conf";
/// Peer snippets as the panel rendered them (no private keys).
pub const PEERS_PATH: &str = "/etc/wireguard/oxploy-peers.conf";
/// Private key, generated on the server, 0600.
pub const KEY_PATH: &str = "/etc/wireguard/oxploy.key";
/// Public key of the server, as wg prints it.
pub const PUB_PATH: &str = "/etc/wireguard/oxploy.pub";

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

async fn ok(ctx: &ServerContext, script: &str) -> bool {
    match ctx.executor().exec(script).await {
        Ok(out) => out.exit_code == 0,
        Err(_) => false,
    }
}

/// Probe what a server has for the mesh (P21.S02 preflight).
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn facts(ctx: &ServerContext, listen_port: u16) -> MeshHostFacts {
    let has_wg_tools =
        ok(ctx, "command -v wg >/dev/null 2>&1 && command -v wg-quick >/dev/null 2>&1").await;
    let has_kernel_module =
        ok(ctx, "test -e /sys/module/wireguard || modprobe -n wireguard >/dev/null 2>&1").await;
    let listen_port_free =
        ok(ctx, &format!("! ss -lun 2>/dev/null | grep -q ':{listen_port} '")).await;
    let config_dir_writable =
        ok(ctx, "mkdir -p /etc/wireguard 2>/dev/null && test -w /etc/wireguard").await;
    MeshHostFacts { has_wg_tools, has_kernel_module, listen_port_free, config_dir_writable }
}

/// Run the preflight on a server and say what is missing.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn preflight(ctx: &ServerContext, listen_port: u16) -> Vec<PreflightCheck> {
    mesh_preflight(&facts(ctx, listen_port).await)
}

/// Ensure the WireGuard keypair of this server exists (generated here, never
/// sent to the panel) and return its public key.
///
/// # Errors
///
/// InfraError when the tools are missing or the key cannot be made or read.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn ensure_public_key(ctx: &ServerContext) -> Result<String, InfraError> {
    let script = format!(
        "install -d -m 700 {WIREGUARD_DIR} && umask 077 && \
         (test -f {KEY_PATH} || wg genkey > {KEY_PATH}) && \
         wg pubkey < {KEY_PATH} > {PUB_PATH} && chmod 644 {PUB_PATH}"
    );
    let out = ctx.executor().exec(&script).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the WireGuard key of this server could not be made (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let bytes = ctx.files().read(Path::new(PUB_PATH)).await?;
    let key = String::from_utf8_lossy(&bytes).trim().to_owned();
    if key.len() != 44 || !key.ends_with('=') {
        return Err(InfraError::OperationFailed(
            "the WireGuard public key read back from the server is not a WireGuard key".to_owned(),
        ));
    }
    Ok(key)
}

/// Write this server's mesh config (its own address, its own key assembled
/// on site, every peer snippet) and bring the interface up.
///
/// # Errors
///
/// InfraError when any step fails; the stderr of the failing step is kept.
#[instrument(skip(ctx, peers), fields(local = ctx.is_local(), peers = peers.len()))]
pub async fn apply(
    ctx: &ServerContext,
    my_ip: Ipv4Addr,
    listen_port: u16,
    peers: &[MeshPeer],
) -> Result<(), InfraError> {
    let mut snippets = String::new();
    for peer in peers {
        snippets.push_str(&render_peer_snippet(peer, listen_port));
    }
    ctx.write_file_atomic(Path::new(PEERS_PATH), snippets.as_bytes()).await?;
    let head = render_interface_head(my_ip, listen_port);
    let script = format!(
        "install -d -m 700 {WIREGUARD_DIR} && umask 077 && \
         (test -f {KEY_PATH} || wg genkey > {KEY_PATH}) && \
         cat > /tmp/oxploy-wg-head <<'OXEOF'\n{head}OXEOF\n\
         {{ cat /tmp/oxploy-wg-head; printf 'PrivateKey = %s\\n' \"$(cat {KEY_PATH})\"; \
         cat {PEERS_PATH}; }} > {CONF_PATH}.tmp && \
         mv {CONF_PATH}.tmp {CONF_PATH} && chmod 600 {CONF_PATH} && \
         rm -f /tmp/oxploy-wg-head && \
         (wg-quick down {MESH_INTERFACE} >/dev/null 2>&1 || true) && \
         wg-quick up {MESH_INTERFACE}"
    );
    let out = ctx.executor().exec(&script).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "wg-quick up {MESH_INTERFACE} failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}

/// Whether the mesh interface is up on this server.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn is_up(ctx: &ServerContext) -> bool {
    ok(ctx, &format!("wg show {MESH_INTERFACE} >/dev/null 2>&1")).await
}

/// Disable the mesh on this server and remove every config it wrote
/// (the acceptance line of P21.S02).
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn disable(ctx: &ServerContext) -> Result<(), InfraError> {
    let script = format!(
        "(wg-quick down {MESH_INTERFACE} >/dev/null 2>&1 || true) && \
         rm -f {CONF_PATH} {PEERS_PATH} {KEY_PATH} {PUB_PATH} /tmp/oxploy-wg-head"
    );
    let out = ctx.executor().exec(&script).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "removing the mesh config failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}

/// Write service-DNS entries into the managed block of /etc/hosts on this
/// server: each logical name resolves to the mesh address of its host.
///
/// The block is replaced whole, so removing a service removes its name.
///
/// # Errors
///
/// InfraError when /etc/hosts cannot be updated.
#[instrument(skip(ctx, entries), fields(local = ctx.is_local(), entries = entries.len()))]
pub async fn apply_service_dns(
    ctx: &ServerContext,
    entries: &[(String, Ipv4Addr)],
) -> Result<(), InfraError> {
    let mut block = String::from("# oxploy-mesh-begin\n");
    for (service, ip) in entries {
        block.push_str(&hosts_entry(service, *ip));
    }
    block.push_str("# oxploy-mesh-end\n");
    let block_path = "/tmp/oxploy-mesh-hosts";
    ctx.write_file_atomic(Path::new(block_path), block.as_bytes()).await?;
    let script = format!(
        "cp /etc/hosts /tmp/hosts.oxploy.bak && \
         sed -i '/# oxploy-mesh-begin/,/# oxploy-mesh-end/d' /tmp/hosts.oxploy.bak && \
         cat {} >> /tmp/hosts.oxploy.bak && \
         cp /tmp/hosts.oxploy.bak /etc/hosts && rm -f {} /tmp/hosts.oxploy.bak",
        shell_quote(block_path),
        shell_quote(block_path)
    );
    let out = ctx.executor().exec(&script).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "/etc/hosts could not be updated with the mesh names (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}
