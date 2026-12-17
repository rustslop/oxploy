//! Network policies enforced with host firewall rules (P21.S05, MSH-011).
//!
//! Rules are rendered to one nftables script per server and applied with
//! nft itself; removing a policy deletes the whole table. eBPF stays
//! optional and only follows if a measured test shows the firewall rules
//! too slow (the step text of P21.S05). What a rule means is decided in
//! oxploy-domain; this module only renders and applies it.

use std::path::Path;

use oxploy_domain::mesh::{NetpolAction, NetpolRule};
use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;

/// The nftables table every policy server carries.
pub const TABLE: &str = "oxploy_netpol";
/// Where the rendered script is kept on the server.
pub const SCRIPT_PATH: &str = "/etc/oxploy/netpol.nft";

fn addr_expr(address: &str) -> String {
    if address.contains('/') { address.trim().to_owned() } else { format!("{}/32", address.trim()) }
}

/// Render the nft script for one service port from its rules.
///
/// Source rules land in the input chain, destination rules in the output
/// chain, and the port ends default-deny where a policy exists.
#[must_use]
pub fn render_nft(rules: &[NetpolRule], service_port: u16) -> String {
    let mut input_deny: Vec<String> = Vec::new();
    let mut input_allow: Vec<String> = Vec::new();
    let mut output_deny: Vec<String> = Vec::new();
    let mut output_allow: Vec<String> = Vec::new();
    for rule in rules {
        let verdict = match rule.action {
            NetpolAction::Allow => "accept",
            NetpolAction::Deny => "drop",
        };
        let proto = match rule.protocol.trim().to_ascii_lowercase().as_str() {
            "udp" => "udp",
            _ => "tcp",
        };
        let port = rule.port.unwrap_or(service_port);
        let deny = rule.action == NetpolAction::Deny;
        if let Some(source) = rule.source.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let line = format!("ip saddr {} {proto} dport {port} {verdict}", addr_expr(source));
            if deny {
                input_deny.push(line);
            } else {
                input_allow.push(line);
            }
        }
        if let Some(destination) =
            rule.destination.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            let line =
                format!("ip daddr {} {proto} dport {port} {verdict}", addr_expr(destination));
            if deny {
                output_deny.push(line);
            } else {
                output_allow.push(line);
            }
        }
        if rule.source.is_none() && rule.destination.is_none() {
            let line = format!("{proto} dport {port} {verdict}");
            if deny {
                input_deny.push(line);
            } else {
                input_allow.push(line);
            }
        }
    }
    // Deny rules run before allow rules so an explicit deny wins over an
    // allow that also matches, as the evaluator decides.
    let mut input = input_deny;
    input.extend(input_allow);
    let mut output = output_deny;
    output.extend(output_allow);
    // Default deny for the service port: an allow rule that matched above
    // accepts first, anything else to this port drops.
    input.push(format!("tcp dport {service_port} drop"));
    input.push(format!("udp dport {service_port} drop"));

    let mut script = String::from("table inet oxploy_netpol\nflush table inet oxploy_netpol\n");
    script.push_str(
        "table inet oxploy_netpol {\n  chain input {\n    type filter hook input priority 0;\n",
    );
    for line in &input {
        script.push_str("    ");
        script.push_str(line);
        script.push('\n');
    }
    script.push_str("  }\n");
    if !output.is_empty() {
        script.push_str("  chain output {\n    type filter hook output priority 0;\n");
        for line in &output {
            script.push_str("    ");
            script.push_str(line);
            script.push('\n');
        }
        script.push_str("  }\n");
    }
    script.push_str("}\n");
    script
}

/// Apply the rendered policy for one service on this server.
///
/// # Errors
///
/// InfraError when nft rejects the script or cannot be run.
#[instrument(skip(ctx, rules), fields(local = ctx.is_local(), rules = rules.len()))]
pub async fn apply(
    ctx: &ServerContext,
    rules: &[NetpolRule],
    service_port: u16,
) -> Result<(), InfraError> {
    let script = render_nft(rules, service_port);
    ctx.write_file_atomic(Path::new(SCRIPT_PATH), script.as_bytes()).await?;
    let out =
        ctx.executor().exec(&format!("nft -c -f {SCRIPT_PATH} && nft -f {SCRIPT_PATH}")).await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "nft refused the network policy (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}

/// Remove every policy rule this module installed on the server, restoring
/// access (the acceptance line of P21.S05).
///
/// # Errors
///
/// InfraError when the table cannot be removed.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn remove(ctx: &ServerContext) -> Result<(), InfraError> {
    let out = ctx
        .executor()
        .exec(&format!("nft delete table inet {TABLE} 2>/dev/null; rm -f {SCRIPT_PATH}; test ! -e {SCRIPT_PATH}"))
        .await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "the network policy could not be removed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: NetpolAction, source: Option<&str>) -> NetpolRule {
        NetpolRule {
            id: None,
            service: "web".into(),
            action,
            protocol: "tcp".into(),
            port: Some(80),
            source: source.map(str::to_owned),
            destination: None,
        }
    }

    #[test]
    fn renders_allow_deny_and_default_deny() {
        let script = render_nft(
            &[
                rule(NetpolAction::Allow, Some("10.99.0.0/16")),
                rule(NetpolAction::Deny, Some("10.99.0.9")),
            ],
            80,
        );
        assert!(script.contains("ip saddr 10.99.0.0/16 tcp dport 80 accept"), "{script}");
        assert!(script.contains("ip saddr 10.99.0.9/32 tcp dport 80 drop"), "{script}");
        assert!(script.contains("tcp dport 80 drop"), "{script}");
        assert!(script.contains("flush table inet oxploy_netpol"), "{script}");
        let deny_at = script.find("10.99.0.9/32").unwrap();
        let allow_at = script.find("10.99.0.0/16").unwrap();
        assert!(deny_at < allow_at, "deny must be rendered before allow:\n{script}");
    }
}
