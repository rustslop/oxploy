//! The security tools of a server (SRV-006 to SRV-009): fail2ban, the ports
//! a server exposes, the settings of `sshd` and the keys allowed to log in,
//! and the sessions and failed logins of a server.
//!
//! Maps to: `dokploy/packages/server/src/services/server-security.ts`
//!
//! Every tool runs on the server of a [`ServerContext`]: through the session
//! of a remote server, or in the shell of the panel host for the local one.
//! A change to `sshd` is committed only after a session opened after the
//! change reached the server again, and the server reverts it by itself
//! otherwise, so nobody locks Oxploy out by it. The key Oxploy reaches a
//! server with is never removed from its authorized keys. The updates waiting
//! are read by [`super::patching`], for every package manager (SRV-010).

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use base64::Engine as _;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::instrument;
use utoipa::ToSchema;

use crate::error::InfraError;
use crate::process::{ProcessExecutor, ProcessOutput};
use crate::server::ServerContext;
use crate::server::context::configured_known_hosts_path;
use crate::server::provision::{detect_distro, install_command};
use crate::ssh::{SshClient, SshPool, resolve_hop_chain};

/// The head of every script: `SUDO` is nothing for root and `sudo -n` for
/// any other user, as the scripts of upstream decide it.
pub(super) const SUDO_PREAMBLE: &str =
    r#"SUDO=""; if [ "$(id -u)" -ne 0 ]; then SUDO="sudo -n"; fi"#;

const FAIL2BAN_JAIL_PATH: &str = "/etc/fail2ban/jail.d/oxploy.local";
const FAIL2BAN_DAEMON_PATH: &str = "/etc/fail2ban/fail2ban.d/oxploy.local";
const FAIL2BAN_BACKEND_PATH: &str = "/etc/fail2ban/jail.d/oxploy-backend.local";
const FAIL2BAN_INSTALL_LOG: &str = "/tmp/oxploy-fail2ban-install.log";

/// The jail that holds the addresses banned by hand from Oxploy: it matches
/// no log and bans on every port until the address is unbanned.
pub const FAIL2BAN_MANUAL_JAIL: &str = "oxploy-manual";

const SSHD_DROPIN_PATH: &str = "/etc/ssh/sshd_config.d/00-oxploy.conf";
const SSHD_DROPIN_BACKUP_PATH: &str = "/etc/ssh/sshd_config.d/.00-oxploy.conf.prev";
const SSHD_MAIN_BACKUP_PATH: &str = "/etc/ssh/sshd_config.oxploy.bak";
/// How long the server waits for the confirmation of a change to `sshd`
/// before it puts the previous configuration back.
const SSH_REVERT_DELAY_SECONDS: u64 = 60;
const SSH_PENDING_MARKER_PATH: &str = "/run/oxploy-ssh-pending";
/// How many times a new session is tried after a change to `sshd`: sshd can
/// refuse one for a moment while it reloads.
const SSH_CONFIRM_ATTEMPTS: u32 = 5;

/// Why a security tool did not do what was asked.
#[derive(Debug, thiserror::Error)]
#[allow(clippy::large_enum_variant)]
pub enum SecurityError {
    /// The server stands against the request, or the request cannot be
    /// carried out on it, and nothing was changed: the message says why.
    #[error("{0}")]
    Refused(String),
    /// The server was asked and did not do it.
    #[error("{0}")]
    Failed(String),
    /// The server could not be reached, or the database not asked.
    #[error(transparent)]
    Infra(#[from] InfraError),
}

/// Run a script on the server of `ctx`, whatever it exits with.
#[allow(clippy::future_not_send)]
async fn exec(ctx: &ServerContext, script: &str) -> Result<ProcessOutput, InfraError> {
    ctx.executor().exec(&format!("{SUDO_PREAMBLE}\n{script}")).await
}

/// The last line a command wrote to stderr, or its exit code.
pub(super) fn reason(output: &ProcessOutput) -> String {
    output
        .stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(|| format!("exit code {}", output.exit_code), ToOwned::to_owned)
}

/// Run a script on the server of `ctx` and return what it wrote to stdout.
///
/// A script that fails is a failure with the last line it wrote to stderr.
#[allow(clippy::future_not_send)]
async fn run(ctx: &ServerContext, script: &str) -> Result<String, SecurityError> {
    let output = exec(ctx, script).await?;
    if output.exit_code != 0 {
        return Err(SecurityError::Failed(reason(&output)));
    }
    Ok(output.stdout)
}

/// Split the output of a script on its `<<section` markers.
pub(super) fn split_sections(output: &str) -> HashMap<&str, Vec<&str>> {
    let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut current: Option<&str> = None;
    for line in output.split('\n') {
        if let Some(name) = line.strip_prefix("<<")
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            current = Some(name);
            sections.entry(name).or_default();
            continue;
        }
        if let Some(name) = current
            && !line.trim().is_empty()
        {
            sections.entry(name).or_default().push(line);
        }
    }
    sections
}

/// The first line of a section of a script's output.
pub(super) fn first_line<'a>(
    sections: &HashMap<&str, Vec<&'a str>>,
    section: &str,
) -> Option<&'a str> {
    sections.get(section)?.first().copied().map(str::trim)
}

/// Whether a section of a script's output holds `key=value`.
fn has_line(sections: &HashMap<&str, Vec<&str>>, section: &str, key: &str, value: &str) -> bool {
    let expected = format!("{key}={value}");
    sections.get(section).is_some_and(|lines| lines.iter().any(|line| line.trim() == expected))
}

fn b64(content: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(content)
}

/// Returns `true` when `value` is an IPv4 or IPv6 address.
#[must_use]
pub fn is_ip(value: &str) -> bool {
    value.parse::<IpAddr>().is_ok()
}

/// Returns `true` when `value` is an IPv4 or IPv6 address, or a network of
/// either in the form `address/prefix`.
#[must_use]
pub fn is_ip_or_cidr(value: &str) -> bool {
    match value.split_once('/') {
        None => is_ip(value),
        Some((address, prefix)) => {
            let longest = if address.contains(':') { 128 } else { 32 };
            address.parse::<IpAddr>().is_ok()
                && !prefix.is_empty()
                && prefix.chars().all(|c| c.is_ascii_digit())
                && prefix.parse::<u8>().is_ok_and(|bits| bits <= longest)
        }
    }
}

/// Returns `true` when `allow_list` lets `ip` in (SRV-020).
///
/// Each entry of the list is an address, which lets that address alone in,
/// or a network in the form `address/prefix`, which lets every address of
/// the network in, as [`is_ip_or_cidr`] accepts them. An empty list lets
/// every address in. An entry that is neither lets nothing in, and an IPv4
/// entry matches an IPv4 peer that an IPv6 socket reports as IPv6.
#[must_use]
pub fn ip_allowed(allow_list: &[String], ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if allow_list.is_empty() {
        return true;
    }
    allow_list.iter().any(|entry| match entry.trim().split_once('/') {
        Some((address, prefix)) => address
            .parse::<IpAddr>()
            .ok()
            .and_then(|network| prefix.parse::<u32>().ok().map(|bits| (network, bits)))
            .is_some_and(|(network, bits)| in_network(ip, network, bits)),
        None => entry.trim().parse::<IpAddr>().is_ok_and(|address| address.to_canonical() == ip),
    })
}

/// Returns `true` when `ip` is in the network of the first `prefix` bits of
/// `network`; a network of no bits holds every address of its kind.
fn in_network(ip: IpAddr, network: IpAddr, prefix: u32) -> bool {
    match (ip, network) {
        (IpAddr::V4(ip), IpAddr::V4(network)) if prefix <= 32 => {
            prefix == 0 || u32::from(ip) >> (32 - prefix) == u32::from(network) >> (32 - prefix)
        }
        (IpAddr::V6(ip), IpAddr::V6(network)) if prefix <= 128 => {
            prefix == 0 || u128::from(ip) >> (128 - prefix) == u128::from(network) >> (128 - prefix)
        }
        _ => false,
    }
}

/// Returns `true` when `value` can be the name of a fail2ban jail.
#[must_use]
pub fn is_jail_name(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// Returns `true` when `value` is a public key fingerprint as `ssh-keygen`
/// writes one: the SHA256 digest of the key.
#[must_use]
pub fn is_fingerprint(value: &str) -> bool {
    value.strip_prefix("SHA256:").is_some_and(|digest| {
        digest.len() == 43
            && digest.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
    })
}

/// Returns `true` when `value` can be the terminal of a login session.
#[must_use]
pub fn is_terminal(value: &str) -> bool {
    value
        .strip_prefix("pts/")
        .or_else(|| value.strip_prefix("tty"))
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
}

/// The SHA256 fingerprint of the public key of a private key, as
/// `ssh-keygen -l` writes it; `None` when the key cannot be read.
#[must_use]
pub fn key_fingerprint(private_key: &str) -> Option<String> {
    let public = SshClient::validate_private_key(private_key).ok()?;
    let blob =
        base64::engine::general_purpose::STANDARD.decode(public.split_whitespace().nth(1)?).ok()?;
    Some(format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(blob))
    ))
}

/// The fingerprint of the key Oxploy reaches the server of `ctx` with; `None`
/// for the local host, which Oxploy reaches with no key.
async fn oxploy_key_fingerprint(
    db: &DatabaseConnection,
    ctx: &ServerContext,
) -> Result<Option<String>, SecurityError> {
    let Some(server_id) = ctx.server_id() else {
        return Ok(None);
    };
    let chain = resolve_hop_chain(db, server_id, &configured_known_hosts_path()).await?;
    Ok(chain.last().and_then(|hop| key_fingerprint(&hop.private_key)))
}

/// What fail2ban does with an address that fails too often, and the
/// addresses it leaves alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Fail2banConfig {
    /// Seconds a ban lasts; -1 until it is lifted by hand.
    pub bantime: i64,
    /// Seconds in which the failures are counted.
    pub findtime: i64,
    /// Failures before a ban.
    pub maxretry: i64,
    /// Addresses and networks never banned, as the administrator gave them.
    pub ignoreip: Vec<String>,
}

/// The configuration of fail2ban a status reports where none was saved.
pub const DEFAULT_FAIL2BAN_CONFIG: Fail2banConfig =
    Fail2banConfig { bantime: 3600, findtime: 600, maxretry: 5, ignoreip: Vec::new() };

/// One jail of fail2ban and its counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Fail2banJail {
    /// Name of the jail.
    pub name: String,
    /// Addresses that failed and are not banned.
    pub currently_failed: u32,
    /// Addresses banned in this jail now.
    pub currently_banned: u32,
    /// Addresses banned in this jail since fail2ban started.
    pub total_banned: u32,
}

/// One address banned in one jail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Fail2banBan {
    /// The banned address.
    pub ip: String,
    /// The jail that banned it.
    pub jail: String,
    /// When it was banned, as fail2ban writes it; `None` where unknown.
    pub banned_at: Option<String>,
    /// When the ban ends; `None` for a permanent ban or where unknown.
    pub expires_at: Option<String>,
    /// Whether the ban never ends by itself.
    pub permanent: bool,
}

/// What fail2ban looks like on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Fail2banStatus {
    /// Whether `fail2ban-client` is on the server.
    pub installed: bool,
    /// Whether the daemon of fail2ban answers.
    pub active: bool,
    /// Whether the configuration of fail2ban is the one saved from Oxploy.
    pub managed_by_oxploy: bool,
    /// The configuration saved from Oxploy, or the default where none was.
    pub config: Fail2banConfig,
    /// The jails and their counters.
    pub jails: Vec<Fail2banJail>,
    /// The addresses banned, with their jails.
    pub bans: Vec<Fail2banBan>,
    /// Why there is nothing to show, where that is so.
    pub message: Option<String>,
}

const FAIL2BAN_STATUS_SCRIPT: &str = r#"
installed=false; $SUDO sh -c 'command -v fail2ban-client' >/dev/null 2>&1 && installed=true
active=false
if [ "$installed" = true ] && $SUDO fail2ban-client ping 2>/dev/null | grep -q pong; then active=true; fi
echo "<<status"
echo "installed=$installed"
echo "active=$active"
echo "<<jails"
if [ "$active" = true ]; then
    jails=$($SUDO fail2ban-client status 2>/dev/null | sed -n 's/.*Jail list:[[:space:]]*//p' | tr -d ' ' | tr ',' ' ')
    for jail in $jails; do
        out=$($SUDO fail2ban-client status "$jail" 2>/dev/null)
        failed=$(printf '%s\n' "$out" | sed -n 's/.*Currently failed:[[:space:]]*//p')
        total=$(printf '%s\n' "$out" | sed -n 's/.*Total banned:[[:space:]]*//p')
        banned=$(printf '%s\n' "$out" | sed -n 's/.*Banned IP list:[[:space:]]*//p')
        echo "$jail|$failed|$total|$banned"
    done
fi
echo "<<bans"
if [ "$active" = true ]; then
    for jail in $jails; do
        $SUDO fail2ban-client get "$jail" banip --with-time 2>/dev/null | while IFS= read -r line; do
            [ -n "$line" ] && echo "$jail|$line"
        done
    done
fi
echo "<<config"
if [ -f /etc/fail2ban/jail.d/oxploy.local ]; then $SUDO cat /etc/fail2ban/jail.d/oxploy.local; fi
"#;

/// Read fail2ban on the server of `ctx`.
///
/// That is whether it is installed and running, its jails, the addresses
/// banned in them and the configuration saved from Oxploy. A server without
/// fail2ban is an answer and not a failure: `installed` is false and
/// `message` says so.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn fail2ban_status(ctx: &ServerContext) -> Result<Fail2banStatus, SecurityError> {
    let output = run(ctx, FAIL2BAN_STATUS_SCRIPT).await?;
    let sections = split_sections(&output);
    let installed = has_line(&sections, "status", "installed", "true");
    let active = has_line(&sections, "status", "active", "true");

    let mut bans: Vec<Fail2banBan> = Vec::new();
    let jails: Vec<Fail2banJail> = sections
        .get("jails")
        .into_iter()
        .flatten()
        .filter_map(|line| {
            let mut parts = line.trim().split('|');
            let name = parts.next()?.trim();
            let failed = parts.next().unwrap_or_default().trim().parse::<u32>().ok();
            let total = parts.next().unwrap_or_default().trim().parse::<u32>().ok();
            let banned = parts.next().unwrap_or_default().split_whitespace().collect::<Vec<_>>();
            bans.extend(banned.iter().map(|ip| Fail2banBan {
                ip: (*ip).to_owned(),
                jail: name.to_owned(),
                banned_at: None,
                expires_at: None,
                permanent: false,
            }));
            Some(Fail2banJail {
                name: name.to_owned(),
                currently_failed: failed.unwrap_or(0),
                currently_banned: u32::try_from(banned.len()).unwrap_or(0),
                total_banned: total.unwrap_or(0),
            })
        })
        .collect();
    // The list with its times needs fail2ban 0.11; an older one keeps the
    // plain list of the jail's status.
    for line in sections.get("bans").into_iter().flatten() {
        let Some((jail, rest)) = line.trim().split_once('|') else {
            continue;
        };
        // `address banned-date banned-time + ban-time = end-date end-time`
        let mut parts = rest.split_whitespace();
        let tokens: Vec<&str> = parts.by_ref().take(6).collect();
        let (Some(ip), Some(date), Some(time), Some(plus), Some(bantime), Some(equals)) = (
            tokens.first(),
            tokens.get(1),
            tokens.get(2),
            tokens.get(3),
            tokens.get(4),
            tokens.get(5),
        ) else {
            continue;
        };
        if *plus != "+" || *equals != "=" {
            continue;
        }
        let permanent = *bantime == "-1";
        let ban = Fail2banBan {
            ip: (*ip).to_owned(),
            jail: jail.to_owned(),
            banned_at: Some(format!("{date} {time}")),
            expires_at: (!permanent).then(|| parts.collect::<Vec<_>>().join(" ")),
            permanent,
        };
        match bans.iter_mut().find(|known| known.jail == ban.jail && known.ip == ban.ip) {
            Some(known) => *known = ban,
            None => bans.push(ban),
        }
    }

    let config = sections
        .get("config")
        .filter(|lines| !lines.is_empty())
        .map(|lines| parse_fail2ban_config(lines));
    let message = (!installed).then(|| {
        "fail2ban is not installed on this server. Save a configuration to install it, where \
         the distribution has a package for it."
            .to_owned()
    });

    Ok(Fail2banStatus {
        installed,
        active,
        managed_by_oxploy: config.is_some(),
        config: config.unwrap_or(DEFAULT_FAIL2BAN_CONFIG),
        jails,
        bans,
        message,
    })
}

/// Read the configuration saved from Oxploy out of its `[DEFAULT]` section.
fn parse_fail2ban_config(lines: &[&str]) -> Fail2banConfig {
    let mut config = DEFAULT_FAIL2BAN_CONFIG;
    let mut in_default = false;
    for line in lines {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_default = line == "[DEFAULT]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !in_default {
            continue;
        }
        let value = value.trim();
        match key.trim() {
            "bantime" | "findtime" | "maxretry" => {
                // A time may carry a unit, as `1h`, which is not read here.
                if let Ok(seconds) = value.parse::<i64>() {
                    match key.trim() {
                        "bantime" => config.bantime = seconds,
                        "findtime" => config.findtime = seconds,
                        _ => config.maxretry = seconds,
                    }
                }
            }
            "ignoreip" => {
                config.ignoreip = value
                    .split_whitespace()
                    .filter(|ip| !matches!(*ip, "127.0.0.1/8" | "::1"))
                    .map(ToOwned::to_owned)
                    .collect();
            }
            _ => {}
        }
    }
    config
}

/// The script that reads on the server what the configuration of fail2ban
/// needs to know before anything is written.
const FAIL2BAN_LOOK_SCRIPT: &str = r#"
echo "<<installed"
$SUDO sh -c 'command -v fail2ban-client' >/dev/null 2>&1 && echo true || echo false
echo "<<client"
printf '%s\n' "${SSH_CONNECTION%% *}"
echo "<<os"
grep -E '^ID=' /etc/os-release 2>/dev/null | cut -d= -f2 | tr -d '"' | head -n 1
"#;

/// The service manager of a server starts fail2ban again, or it is started
/// or reloaded by hand where there is none.
const FAIL2BAN_RESTART: &str = r#"
if command -v systemctl >/dev/null 2>&1; then
    $SUDO systemctl enable fail2ban >/dev/null 2>&1 || true
    $SUDO systemctl restart fail2ban
elif command -v rc-service >/dev/null 2>&1; then
    $SUDO rc-update add fail2ban default >/dev/null 2>&1 || true
    $SUDO rc-service fail2ban restart
elif $SUDO fail2ban-client ping 2>/dev/null | grep -q pong; then
    $SUDO fail2ban-client reload
else
    $SUDO mkdir -p /run/fail2ban
    $SUDO fail2ban-server -b
    n=0
    while [ "$n" -lt 100 ] && ! $SUDO fail2ban-client ping 2>/dev/null | grep -q pong; do
        sleep 0.2
        n=$((n+1))
    done
    $SUDO fail2ban-client ping 2>/dev/null | grep -q pong || {
        echo "fail2ban did not answer after it was started" >&2
        exit 1
    }
fi
"#;

/// The script that installs fail2ban where it is missing, for the package
/// manager of the server; nothing where it is there. `__EPEL__` is replaced
/// by the commands that bring EPEL to the distributions of RHEL.
const FAIL2BAN_INSTALL: &str = r#"
__EPEL__
if ! $SUDO sh -c "export DEBIAN_FRONTEND=noninteractive; __INSTALL__ fail2ban__EXTRA__" >__LOG__ 2>&1; then
    echo "fail2ban could not be installed on __ID__ with __MANAGER__: $(tail -n 1 __LOG__)" >&2
    rm -f __LOG__
    exit 1
fi
rm -f __LOG__
"#;

/// Save the configuration of fail2ban on the server of `ctx`, installing
/// fail2ban where it is missing.
///
/// The loopback networks are never banned, and neither is the address
/// Oxploy's own session came from, which is left alone with the addresses
/// and networks of `config.ignoreip`. The jail of `sshd` is on, on the port
/// sshd listens on, with the `nftables` or the `iptables` ban action the
/// server has. A distribution whose package manager Oxploy does not know
/// gives a clear reason, and nothing is written.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn configure_fail2ban(
    ctx: &ServerContext,
    config: &Fail2banConfig,
) -> Result<(), SecurityError> {
    let output = run(ctx, FAIL2BAN_LOOK_SCRIPT).await?;
    let sections = split_sections(&output);
    let installed = first_line(&sections, "installed") == Some("true");
    let mut ignoreip: Vec<String> = vec!["127.0.0.1/8".to_owned(), "::1".to_owned()];
    if let Some(client) = first_line(&sections, "client").filter(|client| is_ip(client)) {
        ignoreip.push(client.to_owned());
    }
    for ip in &config.ignoreip {
        if is_ip_or_cidr(ip) && !ignoreip.iter().any(|known| known == ip) {
            ignoreip.push(ip.clone());
        }
    }

    let install = if installed {
        String::new()
    } else {
        let distro = detect_distro(first_line(&sections, "os").unwrap_or_default());
        if distro.package_manager == "unknown" {
            return Err(SecurityError::Refused(format!(
                "fail2ban is not installed on this server and {} is no distribution Oxploy can \
                 install it on: install it by hand, then save the configuration again",
                distro.id
            )));
        }
        // fail2ban is in EPEL on the distributions of RHEL, and Debian 12
        // needs python3-systemd to read the journal of sshd.
        let epel = if distro.package_manager == "yum" {
            "\n$SUDO sh -c \"dnf install -y epel-release || yum install -y epel-release\" \
             >/dev/null 2>&1 || true"
        } else {
            ""
        };
        FAIL2BAN_INSTALL
            .replace("__EPEL__", epel)
            .replace("__INSTALL__", &install_command(&distro.package_manager))
            .replace("__EXTRA__", if distro.is_debian_family { " python3-systemd" } else { "" })
            .replace("__LOG__", FAIL2BAN_INSTALL_LOG)
            .replace("__ID__", &distro.id)
            .replace("__MANAGER__", &distro.package_manager)
    };

    // The placeholders stand in for what only the server knows.
    let jail = r##"# Managed by Oxploy
[DEFAULT]
bantime = __BANTIME__
findtime = __FINDTIME__
maxretry = __MAXRETRY__
ignoreip = __IGNOREIP__

[sshd]
enabled = true
port = __SSH_PORT__

# Holds the addresses banned by hand from Oxploy: it matches no log and bans on every port until unbanned
[__MANUAL_JAIL__]
enabled = true
filter = sshd
backend = polling
logpath = /dev/null
banaction = %(banaction_allports)s
bantime = -1
"##
    .replace("__BANTIME__", &config.bantime.to_string())
    .replace("__FINDTIME__", &config.findtime.to_string())
    .replace("__MAXRETRY__", &config.maxretry.to_string())
    .replace("__IGNOREIP__", &ignoreip.join(" "))
    .replace("__MANUAL_JAIL__", FAIL2BAN_MANUAL_JAIL);
    // The default purge of one day would drop the permanent bans from the
    // database of fail2ban the next time it starts.
    let daemon = "# Managed by Oxploy\n[Definition]\ndbpurgeage = 3650d\n";

    let script = format!(
        r##"
set -e
__INSTALL__
SSHD=$(command -v sshd || echo /usr/sbin/sshd)
SSH_PORT=$($SUDO "$SSHD" -T 2>/dev/null | awk '/^port /{{print $2; exit}}')
case "$SSH_PORT" in ''|*[!0-9]*) SSH_PORT=22 ;; esac
# A default of the distribution may name a firewall tool that is not installed, which makes a ban fail silently
if command -v nft >/dev/null 2>&1 || [ -x /usr/sbin/nft ] || [ -x /sbin/nft ]; then
    BANACTION="nftables"; BANACTION_ALLPORTS="nftables[type=allports]"
elif command -v iptables >/dev/null 2>&1 || [ -x /usr/sbin/iptables ] || [ -x /sbin/iptables ]; then
    BANACTION="iptables-multiport"; BANACTION_ALLPORTS="iptables-allports"
else
    echo "Neither nftables nor iptables is installed, so fail2ban cannot block an address" >&2
    exit 1
fi
$SUDO mkdir -p /etc/fail2ban/jail.d
echo "{jail}" | base64 -d | sed -e "s/__SSH_PORT__/$SSH_PORT/" -e "s/__BANACTION_ALLPORTS__/$BANACTION_ALLPORTS/" -e "s/__BANACTION__/$BANACTION/" | $SUDO tee {jail_path} >/dev/null
$SUDO mkdir -p /etc/fail2ban/fail2ban.d
echo "{daemon}" | base64 -d | $SUDO tee {daemon_path} >/dev/null
# Alpine's package enables a second sshd jail of its own that reads /var/log/messages,
# which a host without syslog does not have; Oxploy manages the sshd jail alone.
if [ -f /etc/fail2ban/jail.d/alpine-ssh.conf ]; then
    printf '[sshd-ddos]\nenabled = false\n' | $SUDO tee /etc/fail2ban/jail.d/oxploy-alpine.local >/dev/null
else
    $SUDO rm -f /etc/fail2ban/jail.d/oxploy-alpine.local
fi
# Distributions without auth.log or secure, as Debian 12, log sshd to the
# journal, which only a systemd host has; other hosts get a polling path that
# exists so fail2ban starts there too.
if [ ! -f /var/log/auth.log ] && [ ! -f /var/log/secure ]; then
    if command -v systemctl >/dev/null 2>&1; then
        printf '[sshd]\nbackend = systemd\n' | $SUDO tee {backend_path} >/dev/null
    elif [ -f /var/log/sshd.log ]; then
        printf '[sshd]\nbackend = polling\nlogpath = /var/log/sshd.log\n' | $SUDO tee {backend_path} >/dev/null
    elif [ -f /var/log/messages ]; then
        printf '[sshd]\nbackend = polling\nlogpath = /var/log/messages\n' | $SUDO tee {backend_path} >/dev/null
    else
        printf '[sshd]\nbackend = polling\nlogpath = /dev/null\n' | $SUDO tee {backend_path} >/dev/null
    fi
else
    $SUDO rm -f {backend_path}
fi
{restart}
"##,
        jail = b64(&jail),
        daemon = b64(daemon),
        jail_path = FAIL2BAN_JAIL_PATH,
        daemon_path = FAIL2BAN_DAEMON_PATH,
        backend_path = FAIL2BAN_BACKEND_PATH,
        restart = FAIL2BAN_RESTART,
    )
    .replace("__INSTALL__", &install);

    run(ctx, &script).await?;
    Ok(())
}

/// Start or stop fail2ban on the server of `ctx`, and start it at boot or
/// not. A server without fail2ban says so, and nothing happens.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn set_fail2ban_enabled(ctx: &ServerContext, enabled: bool) -> Result<(), SecurityError> {
    const SCRIPT: &str = r#"
$SUDO sh -c 'command -v fail2ban-client' >/dev/null 2>&1 || { echo "fail2ban is not installed on this server: save a configuration to install it" >&2; exit 1; }
if command -v systemctl >/dev/null 2>&1; then
    $SUDO systemctl __SYSTEMCTL__ fail2ban
elif command -v rc-service >/dev/null 2>&1; then
    __OPENRC__
elif [ "__ENABLED__" = true ]; then
    $SUDO mkdir -p /run/fail2ban
    $SUDO fail2ban-server -b
    n=0
    while [ "$n" -lt 100 ] && ! $SUDO fail2ban-client ping 2>/dev/null | grep -q pong; do
        sleep 0.2
        n=$((n+1))
    done
    $SUDO fail2ban-client ping 2>/dev/null | grep -q pong || {
        echo "fail2ban did not answer after it was started" >&2
        exit 1
    }
else
    $SUDO fail2ban-client stop
fi
"#;
    let script = SCRIPT
        .replace("__SYSTEMCTL__", if enabled { "enable --now" } else { "disable --now" })
        .replace("__ENABLED__", &enabled.to_string())
        .replace(
            "__OPENRC__",
            if enabled {
                "$SUDO rc-update add fail2ban default >/dev/null 2>&1 || true\n    \
                 $SUDO rc-service fail2ban start"
            } else {
                "$SUDO rc-service fail2ban stop\n    \
                 $SUDO rc-update del fail2ban default >/dev/null 2>&1 || true"
            },
        );
    run(ctx, &script).await?;
    Ok(())
}

/// Whether `fail2ban-client` did what it was asked.
///
/// Versions before 1.0 exit with 0 where they failed, and say so in their
/// output only, so that is read too.
fn fail2ban_answer(output: &ProcessOutput) -> Result<&str, SecurityError> {
    let stdout = output.stdout.trim();
    let broken = output.exit_code != 0
        || stdout.to_ascii_lowercase().contains("error")
        || stdout.to_ascii_lowercase().contains("invalid")
        || stdout.contains("does not exist");
    if broken {
        let said = stdout.lines().last().filter(|line| !line.trim().is_empty());
        return Err(SecurityError::Failed(
            said.map_or_else(|| reason(output), |line| format!("fail2ban-client: {}", line.trim())),
        ));
    }
    Ok(stdout.lines().next_back().unwrap_or_default().trim())
}

/// Ban `ip` on the server of `ctx` by hand: on every port, until it is
/// unbanned, in the jail that holds the addresses banned by hand.
///
/// That jail exists once a configuration was saved from Oxploy. The address
/// Oxploy's own session came from is refused, as banning it would cut Oxploy
/// off from the server.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn ban_ip(ctx: &ServerContext, ip: &str) -> Result<(), SecurityError> {
    if !is_ip(ip) {
        return Err(SecurityError::Refused("Invalid IP address".to_owned()));
    }
    let script = format!(
        r#"
if ! $SUDO fail2ban-client status {FAIL2BAN_MANUAL_JAIL} >/dev/null 2>&1; then
    echo "Save the fail2ban configuration from Oxploy before banning an address by hand" >&2
    exit 1
fi
set -- $SSH_CONNECTION
if [ "${{1:-}}" = "{ip}" ]; then
    echo "This is the address Oxploy's own session came from: banning it would cut Oxploy off from the server" >&2
    exit 1
fi
$SUDO fail2ban-client set {FAIL2BAN_MANUAL_JAIL} banip {ip}
"#,
    );
    let output = exec(ctx, &script).await?;
    if output.exit_code != 0 {
        let detail = reason(&output);
        if detail.contains("Oxploy's own session")
            || detail.contains("Save the fail2ban configuration")
        {
            return Err(SecurityError::Refused(detail));
        }
    }
    fail2ban_answer(&output)?;
    Ok(())
}

/// Lift the ban of `ip` in the jail `jail` on the server of `ctx`.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn unban_ip(ctx: &ServerContext, jail: &str, ip: &str) -> Result<(), SecurityError> {
    if !is_jail_name(jail) || !is_ip(ip) {
        return Err(SecurityError::Refused("Invalid jail or IP address".to_owned()));
    }
    let output = exec(ctx, &format!("$SUDO fail2ban-client set {jail} unbanip {ip} 2>&1")).await?;
    if fail2ban_answer(&output)? == "0" {
        return Err(SecurityError::Refused(format!("{ip} is not banned in {jail}")));
    }
    Ok(())
}

/// How much a port that listens on a server should worry about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(rename_all = "lowercase")]
pub enum PortRisk {
    /// An administration interface without a password, open to all.
    Critical,
    /// A service that should not be reached from outside.
    High,
    /// A port with no known service behind it.
    Medium,
    /// A port a server is meant to expose.
    Info,
}

/// What a known port serves.
#[derive(Clone, Copy)]
struct KnownPort {
    label: &'static str,
    risk: PortRisk,
}

/// The ports that say what they serve, as `tcp/22`.
fn known_port(key: &str) -> Option<KnownPort> {
    Some(match key {
        "tcp/22" => KnownPort { label: "SSH", risk: PortRisk::Info },
        "tcp/80" => KnownPort { label: "HTTP (proxy)", risk: PortRisk::Info },
        "tcp/443" => KnownPort { label: "HTTPS (proxy)", risk: PortRisk::Info },
        "udp/443" => KnownPort { label: "HTTP/3 (proxy)", risk: PortRisk::Info },
        "tcp/2375" => KnownPort { label: "Docker API (unencrypted)", risk: PortRisk::Critical },
        "tcp/2376" => KnownPort { label: "Docker API (TLS)", risk: PortRisk::High },
        "tcp/2377" => KnownPort { label: "Docker Swarm management", risk: PortRisk::High },
        "tcp/7946" | "udp/7946" => {
            KnownPort { label: "Docker Swarm node communication", risk: PortRisk::High }
        }
        "udp/4789" => {
            KnownPort { label: "Docker Swarm overlay network (VXLAN)", risk: PortRisk::High }
        }
        "tcp/8080" => KnownPort { label: "Proxy dashboard", risk: PortRisk::High },
        "tcp/5432" => KnownPort { label: "PostgreSQL", risk: PortRisk::High },
        "tcp/3306" => KnownPort { label: "MySQL / MariaDB", risk: PortRisk::High },
        "tcp/27017" => KnownPort { label: "MongoDB", risk: PortRisk::High },
        "tcp/6379" => KnownPort { label: "Redis", risk: PortRisk::High },
        _ => return None,
    })
}

/// One port a server listens on for the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ExposedPort {
    /// `tcp` or `udp`.
    pub protocol: String,
    /// The port.
    pub port: u16,
    /// The addresses it listens on.
    pub addresses: Vec<String>,
    /// The process that listens, where the server says so.
    pub process: Option<String>,
    /// The container of Docker that publishes the port, where one does.
    pub docker_name: Option<String>,
    /// What the port serves, where it is a known one.
    pub label: Option<String>,
    /// How much the port should worry about.
    pub risk: PortRisk,
}

/// Whether a firewall is in front of the ports of a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UfwStatus {
    /// Whether `ufw` is on the server.
    pub installed: bool,
    /// Whether it is on.
    pub active: bool,
    /// What it does with a connection nobody allowed: `deny` or `allow`.
    pub default_incoming: Option<String>,
}

/// The ports a server listens on for the network, the riskiest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ExposedPorts {
    /// The ports, each with the addresses it listens on.
    pub ports: Vec<ExposedPort>,
    /// The firewall of the server.
    pub ufw: UfwStatus,
}

const EXPOSED_PORTS_SCRIPT: &str = r#"
echo "<<ss"
$SUDO ss -H -tulpn 2>/dev/null || true
echo "<<containers"
$SUDO docker ps --format '{{.Names}}\t{{.Ports}}' 2>/dev/null || true
echo "<<services"
$SUDO docker service ls --format '{{.Name}}\t{{.Ports}}' 2>/dev/null || true
echo "<<ufw"
if command -v ufw >/dev/null 2>&1; then
    echo "installed=true"
    $SUDO ufw status verbose 2>/dev/null | grep -q "^Status: active" && echo "active=true" || echo "active=false"
    echo "defaultIncoming=$($SUDO ufw status verbose 2>/dev/null | awk '/^Default:/ { print $2; exit }')"
else
    echo "installed=false"
fi
"#;

/// The host ports of the mappings of a container, each as its protocol and
/// its port: `0.0.0.0:80->80/tcp` gives `tcp` and 80.
fn published_ports(ports: &str) -> Vec<(String, u16)> {
    ports
        .split(", ")
        .filter_map(|mapping| {
            let (host, container) = mapping.split_once("->")?;
            if host.contains('-') || container.contains('-') {
                return None;
            }
            let (_, protocol) = container.rsplit_once('/')?;
            let port = host.rsplit_once(':').map_or(host, |(_, port)| port).parse::<u16>().ok()?;
            Some((protocol.to_owned(), port))
        })
        .collect()
}

fn is_loopback(host: &str) -> bool {
    host.starts_with("127.") || host == "::1" || host == "localhost"
}

/// Read the ports the server of `ctx` listens on for the network.
///
/// Loopback is left out. A port that a container of Docker publishes names
/// that container, and a known port says what it serves and how much it
/// should worry about; any other is of medium risk.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn exposed_ports(ctx: &ServerContext) -> Result<ExposedPorts, SecurityError> {
    let output = run(ctx, EXPOSED_PORTS_SCRIPT).await?;
    let sections = split_sections(&output);
    let mut docker_ports: HashMap<(String, u16), String> = HashMap::new();
    for line in sections
        .get("services")
        .into_iter()
        .flatten()
        .chain(sections.get("containers").into_iter().flatten())
    {
        let Some((name, ports)) = line.split_once('\t') else {
            continue;
        };
        for published in published_ports(ports) {
            docker_ports.entry(published).or_insert_with(|| name.to_owned());
        }
    }

    let mut ports: Vec<ExposedPort> = Vec::new();
    for line in sections.get("ss").into_iter().flatten() {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let (Some(protocol), Some(local)) = (columns.first(), columns.get(4)) else {
            continue;
        };
        if *protocol != "tcp" && *protocol != "udp" {
            continue;
        }
        let Some((host_raw, port)) = local.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port.parse::<u16>() else {
            continue;
        };
        let host = host_raw
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split('%')
            .next()
            .unwrap_or_default();
        if is_loopback(host) {
            continue;
        }
        if let Some(existing) =
            ports.iter_mut().find(|entry| entry.protocol == *protocol && entry.port == port)
        {
            if !existing.addresses.iter().any(|known| known == host) {
                existing.addresses.push(host.to_owned());
            }
            continue;
        }
        let process = columns.get(6..).map_or_else(String::new, |rest| rest.join(" "));
        let process = process
            .split_once("users:((\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(name, _)| name.to_owned());
        let known = known_port(&format!("{protocol}/{port}"));
        ports.push(ExposedPort {
            protocol: (*protocol).to_owned(),
            port,
            addresses: vec![host.to_owned()],
            process,
            docker_name: docker_ports.get(&((*protocol).to_owned(), port)).cloned(),
            label: known.map(|k| k.label.to_owned()),
            risk: known.map_or(PortRisk::Medium, |k| k.risk),
        });
    }
    ports.sort_by(|a, b| a.risk.cmp(&b.risk).then(a.port.cmp(&b.port)));

    let ufw_line = |key: &str| {
        sections
            .get("ufw")
            .into_iter()
            .flatten()
            .find_map(|line| line.trim().strip_prefix(key))
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    };
    Ok(ExposedPorts {
        ports,
        ufw: UfwStatus {
            installed: ufw_line("installed=").as_deref() == Some("true"),
            active: ufw_line("active=").as_deref() == Some("true"),
            default_incoming: ufw_line("defaultIncoming="),
        },
    })
}

/// Whether `root` may log in over SSH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[schema(rename_all = "kebab-case")]
pub enum PermitRootLogin {
    /// With a password or a key.
    Yes,
    /// With a key only.
    ProhibitPassword,
    /// Never.
    No,
}

impl PermitRootLogin {
    /// The value as `sshd` writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::ProhibitPassword => "prohibit-password",
            Self::No => "no",
        }
    }

    /// The value `sshd -T` reports, `without-password` being its older name
    /// for a key-only login.
    fn parse(value: &str) -> Self {
        match value {
            "yes" => Self::Yes,
            "no" => Self::No,
            _ => Self::ProhibitPassword,
        }
    }
}

/// The settings of `sshd` a change from Oxploy can make.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SshSettings {
    /// Whether a password may log in.
    pub password_authentication: bool,
    /// Whether `root` may log in.
    pub permit_root_login: PermitRootLogin,
    /// How many attempts to log in one connection allows.
    pub max_auth_tries: i64,
}

/// One key allowed to log in as the user Oxploy reaches the server with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuthorizedKey {
    /// The line of `authorized_keys` the key is on.
    pub line: u32,
    /// The size of the key in bits.
    pub bits: u32,
    /// Its SHA256 fingerprint.
    pub fingerprint: String,
    /// Its comment; empty where it has none.
    pub comment: String,
    /// Its type, as `ED25519`.
    pub key_type: String,
    /// Whether it is the key Oxploy reaches this server with.
    pub used_by_oxploy: bool,
}

/// The settings of `sshd` on a server and the keys allowed to log in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SshSecurity {
    /// The user Oxploy reaches the server with.
    pub username: String,
    /// The port sshd listens on.
    pub port: u16,
    /// The settings as sshd applies them now.
    pub settings: SshSettings,
    /// Whether a key may log in.
    pub pubkey_authentication: bool,
    /// Whether the settings come from the file Oxploy wrote.
    pub managed_by_oxploy: bool,
    /// The keys allowed to log in as the user.
    pub authorized_keys: Vec<AuthorizedKey>,
}

const SSH_SECURITY_SCRIPT: &str = r#"
SSHD=$(command -v sshd || echo /usr/sbin/sshd)
echo "<<user"
id -un
echo "<<sshd"
$SUDO "$SSHD" -T 2>/dev/null | grep -Ei '^(port|permitrootlogin|passwordauthentication|pubkeyauthentication|maxauthtries) ' || true
echo "<<dropin"
[ -f /etc/ssh/sshd_config.d/00-oxploy.conf ] && echo "present=true" || echo "present=false"
echo "<<keys"
f="$HOME/.ssh/authorized_keys"
if [ -f "$f" ]; then
    i=0
    while IFS= read -r line || [ -n "$line" ]; do
        i=$((i+1))
        case "$line" in '' | '#'*) continue ;; esac
        fp=$(printf '%s\n' "$line" | ssh-keygen -lf /dev/stdin 2>/dev/null) || continue
        printf '%s|%s\n' "$i" "$fp"
    done < "$f"
fi
"#;

/// Read one line of `ssh-keygen -l` out of what the script prints, as
/// `line|bits fingerprint comment (type)`.
fn parse_authorized_key(line: &str) -> Option<AuthorizedKey> {
    let (number, details) = line.trim().split_once('|')?;
    let (head, type_) = details.rsplit_once(" (")?;
    let key_type = type_.strip_suffix(')')?;
    let mut parts = head.split_whitespace();
    let bits = parts.next()?.parse::<u32>().ok()?;
    let fingerprint = parts.next()?;
    let comment = parts.collect::<Vec<_>>().join(" ");
    Some(AuthorizedKey {
        line: number.parse::<u32>().ok()?,
        bits,
        fingerprint: fingerprint.to_owned(),
        comment: if comment == "no comment" { String::new() } else { comment },
        key_type: key_type.to_owned(),
        used_by_oxploy: false,
    })
}

/// Read the settings of `sshd` on the server of `ctx` and the keys allowed to
/// log in as the user Oxploy reaches it with.
///
/// The settings are the ones sshd applies now, read through `sshd -T`. The
/// key Oxploy reaches the server with is marked among the keys.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn ssh_security(
    db: &DatabaseConnection,
    ctx: &ServerContext,
) -> Result<SshSecurity, SecurityError> {
    let output = run(ctx, SSH_SECURITY_SCRIPT).await?;
    let sections = split_sections(&output);
    let mut effective: HashMap<String, &str> = HashMap::new();
    for line in sections.get("sshd").into_iter().flatten() {
        if let Some((key, value)) = line.trim().split_once(char::is_whitespace) {
            effective.insert(key.to_ascii_lowercase(), value.trim());
        }
    }
    let oxploy_key = oxploy_key_fingerprint(db, ctx).await?;
    let authorized_keys: Vec<AuthorizedKey> = sections
        .get("keys")
        .into_iter()
        .flatten()
        .filter_map(|line| parse_authorized_key(line))
        .map(|mut key| {
            key.used_by_oxploy = oxploy_key.as_ref().is_some_and(|own| *own == key.fingerprint);
            key
        })
        .collect();

    let session = ctx.ssh().map(|ssh| ssh.config());
    let username = session.map_or_else(
        || first_line(&sections, "user").unwrap_or_default().to_owned(),
        |config| config.username.clone(),
    );
    let port = effective
        .get("port")
        .and_then(|ports| ports.split_whitespace().next())
        .and_then(|port| port.parse::<u16>().ok())
        .or_else(|| session.map(|config| config.port))
        .unwrap_or(22);

    Ok(SshSecurity {
        username,
        port,
        settings: SshSettings {
            password_authentication: effective.get("passwordauthentication") == Some(&"yes"),
            permit_root_login: PermitRootLogin::parse(
                effective.get("permitrootlogin").copied().unwrap_or_default(),
            ),
            max_auth_tries: effective
                .get("maxauthtries")
                .and_then(|tries| tries.parse::<i64>().ok())
                .unwrap_or(6),
        },
        pubkey_authentication: effective.get("pubkeyauthentication") != Some(&"no"),
        managed_by_oxploy: first_line(&sections, "dropin") == Some("present=true"),
        authorized_keys,
    })
}

/// The script that writes the settings of `sshd` and reloads it, a revert
/// waiting behind it. `__ROOT__` stands for the values `sshd -T` may report
/// for the root login asked for.
const SSH_APPLY: &str = r#"
set -e
SSHD=$(command -v sshd || echo /usr/sbin/sshd)
# A change still waiting for its confirmation shares the backup files, so a second one would break its rollback
if [ -n "$($SUDO find __PENDING__ -mmin -3 2>/dev/null)" ]; then
    echo "Another SSH change is still waiting for confirmation, try again in a minute" >&2
    exit 1
fi
printf '%s\n' "__TOKEN__" | $SUDO tee __PENDING__ >/dev/null
fail() {
    $SUDO sh -c 'if [ -f __DROPIN_BACKUP__ ]; then mv __DROPIN_BACKUP__ __DROPIN__; else rm -f __DROPIN__; fi; if [ -f __MAIN_BACKUP__ ]; then mv __MAIN_BACKUP__ /etc/ssh/sshd_config; fi'
    $SUDO rm -f __PENDING__
    echo "$1" >&2
    exit 1
}
reload_sshd() {
    if command -v systemctl >/dev/null 2>&1; then
        $SUDO systemctl reload ssh 2>/dev/null || $SUDO systemctl reload sshd 2>/dev/null
        return $?
    fi
    if command -v rc-service >/dev/null 2>&1; then
        $SUDO rc-service sshd reload 2>/dev/null
        return $?
    fi
    for pidfile in /run/sshd.pid /var/run/sshd.pid; do
        if [ -s "$pidfile" ]; then
            $SUDO kill -HUP "$(cat "$pidfile")" 2>/dev/null
            return $?
        fi
    done
    $SUDO pkill -HUP -x sshd 2>/dev/null
}
$SUDO mkdir -p /etc/ssh/sshd_config.d
$SUDO rm -f __MAIN_BACKUP__
# sshd keeps the first value it reads, so the drop-in has to be included before any other directive
FIRST_DIRECTIVE=$($SUDO grep -vE '^[[:space:]]*(#|$)' /etc/ssh/sshd_config | head -n 1)
if ! printf '%s\n' "$FIRST_DIRECTIVE" | grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf'; then
    $SUDO cp /etc/ssh/sshd_config __MAIN_BACKUP__
    $SUDO sed -i '1i Include /etc/ssh/sshd_config.d/*.conf' /etc/ssh/sshd_config
fi
if [ -f __DROPIN__ ]; then $SUDO cp __DROPIN__ __DROPIN_BACKUP__; else $SUDO rm -f __DROPIN_BACKUP__; fi
echo "__DROPIN_B64__" | base64 -d | $SUDO tee __DROPIN__ >/dev/null
$SUDO "$SSHD" -t || fail "Invalid SSH configuration, changes were reverted"
EFFECTIVE=$($SUDO "$SSHD" -T 2>/dev/null) || fail "sshd could not read its configuration, changes were reverted"
printf '%s\n' "$EFFECTIVE" | grep -qx "passwordauthentication __PASSWORD__" \
    && printf '%s\n' "$EFFECTIVE" | grep -qxE "permitrootlogin (__ROOT__)" \
    && printf '%s\n' "$EFFECTIVE" | grep -qx "maxauthtries __TRIES__" \
    || fail "Another SSH configuration file overrides these settings, changes were reverted"
echo "__REVERT_B64__" | base64 -d | $SUDO tee __REVERT_SCRIPT__ >/dev/null
$SUDO nohup sh __REVERT_SCRIPT__ </dev/null >/dev/null 2>&1 &
kill -0 $! 2>/dev/null || fail "Could not schedule the automatic rollback, changes were reverted"
reload_sshd || fail "sshd could not be reloaded, changes were reverted"
"#;

/// What the server runs by itself after [`SSH_REVERT_DELAY_SECONDS`] when no
/// new session confirmed the change: the previous files go back and sshd is
/// reloaded again.
const SSH_REVERT: &str = r#"
sleep __DELAY__
if [ -f __CONFIRM__ ]; then
    rm -f __CONFIRM__ __REVERT_SCRIPT__
    exit 0
fi
if [ "$(cat __PENDING__ 2>/dev/null)" = "__TOKEN__" ]; then
    if [ -f __DROPIN_BACKUP__ ]; then mv __DROPIN_BACKUP__ __DROPIN__; else rm -f __DROPIN__; fi
    if [ -f __MAIN_BACKUP__ ]; then mv __MAIN_BACKUP__ /etc/ssh/sshd_config; fi
    if command -v systemctl >/dev/null 2>&1; then
        systemctl reload ssh 2>/dev/null || systemctl reload sshd 2>/dev/null || true
    elif command -v rc-service >/dev/null 2>&1; then
        rc-service sshd reload 2>/dev/null || true
    elif [ -s /run/sshd.pid ]; then
        kill -HUP "$(cat /run/sshd.pid)" 2>/dev/null || true
    elif [ -s /var/run/sshd.pid ]; then
        kill -HUP "$(cat /var/run/sshd.pid)" 2>/dev/null || true
    else
        pkill -HUP -x sshd 2>/dev/null || true
    fi
    rm -f __PENDING__
fi
rm -f __REVERT_SCRIPT__
"#;

/// Change the settings of `sshd` on the server of `ctx`.
///
/// The settings go into a drop-in of `sshd`, which is read before any other
/// directive, after the files it replaces were put aside. A configuration
/// sshd rejects, or one another file overrides, is put back at once. Then
/// sshd is reloaded, with a revert waiting on the server, and the change is
/// committed only by a session opened after the reload reaching the server
/// again; without it the server reverts within
/// [`SSH_REVERT_DELAY_SECONDS`] and this is an error that says so.
///
/// `db` resolves the key and the route of the server for that session. The
/// local host cannot be changed, as Oxploy reaches it with no session to
/// prove the change safe, and `root` stays allowed a key where Oxploy logs
/// in as `root`.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn update_ssh_settings(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    settings: &SshSettings,
) -> Result<(), SecurityError> {
    let Some(server_id) = ctx.server_id() else {
        return Err(SecurityError::Refused(
            "The SSH settings of the local host cannot be changed from Oxploy: it reaches that \
             host with no SSH session, so a new connection could not prove the change safe"
                .to_owned(),
        ));
    };
    if ctx.ssh().is_some_and(|ssh| ssh.config().username == "root")
        && settings.permit_root_login == PermitRootLogin::No
    {
        return Err(SecurityError::Refused(
            "Oxploy connects to this server as root. Use 'prohibit-password' instead of \
             disabling root login, or connect with a sudo user first"
                .to_owned(),
        ));
    }

    let token = format!("{:032x}", ulid::Ulid::new().0);
    let confirm_file = format!("/run/oxploy-ssh-confirm-{token}");
    let revert_script = format!("/run/oxploy-ssh-revert-{token}.sh");
    let password = if settings.password_authentication { "yes" } else { "no" };
    let root = match settings.permit_root_login {
        PermitRootLogin::ProhibitPassword => "prohibit-password|without-password".to_owned(),
        other => other.as_str().to_owned(),
    };
    let dropin = r##"# Managed by Oxploy
PasswordAuthentication __PASSWORD__
ChallengeResponseAuthentication __PASSWORD__
PermitRootLogin __ROOT__
MaxAuthTries __TRIES__
"##
    .replace("__PASSWORD__", password)
    .replace("__ROOT__", settings.permit_root_login.as_str())
    .replace("__TRIES__", &settings.max_auth_tries.to_string());
    let paths = [
        ("__PENDING__", SSH_PENDING_MARKER_PATH),
        ("__DROPIN__", SSHD_DROPIN_PATH),
        ("__DROPIN_BACKUP__", SSHD_DROPIN_BACKUP_PATH),
        ("__MAIN_BACKUP__", SSHD_MAIN_BACKUP_PATH),
        ("__REVERT_SCRIPT__", revert_script.as_str()),
        ("__CONFIRM__", confirm_file.as_str()),
    ];
    let with_paths = |script: &str| {
        paths.iter().fold(script.to_owned(), |script, (from, to)| script.replace(from, to))
    };
    let revert = with_paths(SSH_REVERT)
        .replace("__DELAY__", &SSH_REVERT_DELAY_SECONDS.to_string())
        .replace("__TOKEN__", &token);
    let apply = with_paths(SSH_APPLY)
        .replace("__TOKEN__", &token)
        .replace("__DROPIN_B64__", &b64(&dropin))
        .replace("__REVERT_B64__", &b64(&revert))
        .replace("__PASSWORD__", password)
        .replace("__ROOT__", &root)
        .replace("__TRIES__", &settings.max_auth_tries.to_string());
    let applied = exec(ctx, &apply).await?;
    if applied.exit_code != 0 {
        return Err(SecurityError::Refused(reason(&applied)));
    }

    // A session opened now proves that the new configuration still lets
    // Oxploy in; the pooled one was open before the change and proves nothing.
    let confirm = format!(
        "$SUDO touch {confirm_file} && $SUDO rm -f {SSHD_MAIN_BACKUP_PATH} {SSHD_DROPIN_BACKUP_PATH} {SSH_PENDING_MARKER_PATH}"
    );
    let known_hosts_path = configured_known_hosts_path();
    for _ in 1..=SSH_CONFIRM_ATTEMPTS {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let confirmed = match SshPool::global()
            .connect_unpooled_for_server(db, server_id, &known_hosts_path)
            .await
        {
            Ok(session) => {
                let confirmed =
                    session.execute_command(&format!("{SUDO_PREAMBLE}\n{confirm}")).await;
                session.disconnect().await;
                confirmed
            }
            Err(err) => {
                tracing::debug!(error = %err, server_id, "no new session reached the server");
                continue;
            }
        };
        if confirmed.is_ok_and(|output| output.exit_code == 0) {
            return Ok(());
        }
    }
    Err(SecurityError::Refused(format!(
        "Oxploy could not reconnect after applying the SSH settings. They are reverted on the \
         server within {SSH_REVERT_DELAY_SECONDS} seconds"
    )))
}

/// Remove the key of `fingerprint` from the keys allowed to log in as the
/// user Oxploy reaches the server of `ctx` with.
///
/// The key Oxploy itself reaches the server with is refused, and a key that
/// is not there is an error; nothing else in the file changes.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn remove_authorized_key(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    fingerprint: &str,
) -> Result<(), SecurityError> {
    if !is_fingerprint(fingerprint) {
        return Err(SecurityError::Refused("Invalid key fingerprint".to_owned()));
    }
    if oxploy_key_fingerprint(db, ctx).await?.as_deref() == Some(fingerprint) {
        return Err(SecurityError::Refused(
            "This is the key Oxploy uses to connect to the server and can't be removed".to_owned(),
        ));
    }
    const REMOVE: &str = r#"
set -e
f="$HOME/.ssh/authorized_keys"
target=__FINGERPRINT__
# Without the lock, two removals at once both rewrite the original file and one of the keys comes back.
# A mkdir spinlock, not flock: busybox flock (an Alpine server's) takes no fd form and fails at once.
lockdir="$f.oxploy.lockdir"
tried=0
while ! mkdir "$lockdir" 2>/dev/null; do
    tried=$((tried + 1))
    [ "$tried" -lt 60 ] || { echo "Another key removal is in progress, try again" >&2; exit 1; }
    sleep 0.5
done
trap 'rmdir "$lockdir" 2>/dev/null' EXIT INT TERM
tmp=$(mktemp)
removed=0
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) printf '%s\n' "$line" >> "$tmp"; continue ;; esac
    fp=$(printf '%s\n' "$line" | ssh-keygen -lf /dev/stdin 2>/dev/null | awk '{print $2}')
    if [ "$fp" = "$target" ]; then removed=$((removed+1)); continue; fi
    printf '%s\n' "$line" >> "$tmp"
done < "$f"
if [ "$removed" -eq 0 ]; then rm -f "$tmp"; echo "Key not found" >&2; exit 1; fi
cp "$f" "$f.oxploy.bak"
# Writing through the existing file keeps its owner and permissions
cat "$tmp" > "$f"
rm -f "$tmp"
"#;
    run(ctx, &REMOVE.replace("__FINGERPRINT__", fingerprint)).await?;
    Ok(())
}

/// A session logged in on a server now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ActiveSession {
    /// The user of the session.
    pub user: String,
    /// Its terminal, as `pts/0`.
    pub terminal: String,
    /// When it began, as the server writes it.
    pub since: String,
    /// The address it came from; `None` where the server does not say.
    pub from: Option<String>,
}

/// A login that ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecentLogin {
    /// The user that logged in.
    pub user: String,
    /// The terminal of the login, as the server writes it.
    pub terminal: String,
    /// The address it came from.
    pub from: String,
    /// When it was, as the server writes it.
    pub when: String,
}

/// An address that failed to log in, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FailedLoginSource {
    /// The address.
    pub ip: String,
    /// The failures from it.
    pub attempts: u32,
}

/// The sessions and the logins of a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ServerActivity {
    /// The sessions logged in now.
    pub active_sessions: Vec<ActiveSession>,
    /// The last logins that ended.
    pub recent_logins: Vec<RecentLogin>,
    /// The addresses that failed to log in, the busiest first.
    pub failed_logins: Vec<FailedLoginSource>,
    /// How many failures that makes.
    pub failed_logins_total: u32,
    /// From how many addresses.
    pub failed_logins_unique_ips: u32,
    /// What the failures were read from: 24 hours of the journal, or the end
    /// of a log file, which carries no reliable date.
    pub failed_logins_window: &'static str,
}

const ACTIVITY_SCRIPT: &str = r#"
echo "<<sessions"
who 2>/dev/null || true
echo "<<logins"
last -i -w -n 20 2>/dev/null | grep -vE '^(reboot|wtmp|$)' || true
echo "<<failed"
LOGS=""
SOURCE=none
if command -v journalctl >/dev/null 2>&1 && [ -n "$($SUDO journalctl _COMM=sshd _COMM=sshd-session -n 1 -q --no-pager 2>/dev/null)" ]; then
    SOURCE=journal
    LOGS=$($SUDO journalctl _COMM=sshd _COMM=sshd-session --since "24 hours ago" --no-pager -o cat 2>/dev/null || true)
elif [ -f /var/log/auth.log ]; then
    SOURCE=file
    LOGS=$($SUDO tail -n 50000 /var/log/auth.log)
elif [ -f /var/log/secure ]; then
    SOURCE=file
    LOGS=$($SUDO tail -n 50000 /var/log/secure)
fi
COUNTS=$(printf '%s\n' "$LOGS" | grep -E "Failed password|Invalid user|Connection closed by invalid user|authentication failure" \
    | grep -oE "from [0-9a-fA-F:.]+" | awk '{print $2}' | sort | uniq -c | sort -rn || true)
printf '%s\n' "$COUNTS" | head -5000
echo "<<failedSummary"
printf '%s\n' "$COUNTS" | awk 'NF { total += $1; ips++ } END { print total + 0, ips + 0 }'
echo "<<failedSource"
echo "$SOURCE"
"#;

/// Read the sessions logged in on the server of `ctx`, the last logins and
/// the addresses that failed to log in.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn server_activity(ctx: &ServerContext) -> Result<ServerActivity, SecurityError> {
    let output = run(ctx, ACTIVITY_SCRIPT).await?;
    let sections = split_sections(&output);

    let active_sessions = sections
        .get("sessions")
        .into_iter()
        .flatten()
        .filter_map(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            let user = tokens.first()?.to_string();
            // Some distributions' `who` (systemd-aware coreutils) print the
            // service before the terminal, e.g. `axent sshd pts/0 ...`; the
            // terminal is the first token that names a tty.
            let terminal_at = tokens
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, token)| token.starts_with("pts/") || token.starts_with("tty"))
                .map_or(1, |(index, _)| index);
            let terminal = tokens.get(terminal_at)?.to_string();
            let written = tokens.get(terminal_at + 1..)?.join(" ");
            // `date time (address)`, where the server knows the address
            let (since, from) = match written.strip_suffix(')') {
                Some(head) => head.rfind('(').map_or_else(
                    || (written.clone(), None),
                    |open| (head[..open].trim_end().to_owned(), Some(head[open + 1..].to_owned())),
                ),
                None => (written, None),
            };
            Some(ActiveSession { user, terminal, since, from })
        })
        .collect();
    let recent_logins = sections
        .get("logins")
        .into_iter()
        .flatten()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            Some(RecentLogin {
                user: columns.next()?.to_owned(),
                terminal: columns.next()?.to_owned(),
                from: columns.next()?.to_owned(),
                when: columns.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    let failed_logins = sections
        .get("failed")
        .into_iter()
        .flatten()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let (attempts, ip) = (columns.next()?.parse::<u32>().ok()?, columns.next()?);
            is_ip(ip).then(|| FailedLoginSource { ip: ip.to_owned(), attempts })
        })
        .collect();
    let mut summary = first_line(&sections, "failedSummary")
        .unwrap_or_default()
        .split_whitespace()
        .map(|number| number.parse::<u32>().unwrap_or(0));

    Ok(ServerActivity {
        active_sessions,
        recent_logins,
        failed_logins,
        failed_logins_total: summary.next().unwrap_or(0),
        failed_logins_unique_ips: summary.next().unwrap_or(0),
        failed_logins_window: if first_line(&sections, "failedSource") == Some("file") {
            "logFile"
        } else {
            "24h"
        },
    })
}

/// End the session on `terminal` on the server of `ctx`, banning `ban`
/// first where one is given, so that the session cannot come back in between.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn disconnect_session(
    ctx: &ServerContext,
    terminal: &str,
    ban: Option<&str>,
) -> Result<(), SecurityError> {
    if !is_terminal(terminal) {
        return Err(SecurityError::Refused("Invalid terminal".to_owned()));
    }
    if let Some(ip) = ban {
        ban_ip(ctx, ip).await?;
    }
    let script = format!(
        r#"
if ! $SUDO pkill -KILL -t {terminal} 2>/dev/null; then
    echo "No active session found on {terminal}" >&2
    exit 1
fi
"#
    );
    run(ctx, &script).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn ip_allowed_matches_plain_addresses_and_networks() {
        let v4 = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
        assert!(ip_allowed(&["10.0.0.5".to_owned()], v4));
        assert!(!ip_allowed(&["10.0.0.6".to_owned()], v4));
        assert!(ip_allowed(&["10.0.0.0/24".to_owned()], v4));
        assert!(!ip_allowed(&["10.0.1.0/24".to_owned()], v4));
        assert!(ip_allowed(&[], v4));
        assert!(!ip_allowed(&["not-an-ip".to_owned()], v4));
        let v6_mapped =
            IpAddr::V6(Ipv6Addr::from([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 10, 0, 0, 5]));
        assert!(ip_allowed(&["10.0.0.5".to_owned()], v6_mapped));
    }

    #[test]
    fn address_validators() {
        assert!(is_ip("127.0.0.1"));
        assert!(is_ip("::1"));
        assert!(!is_ip("127.0.0.1/32"));
        assert!(!is_ip("999.0.0.1"));
        assert!(is_ip_or_cidr("10.0.0.0/8"));
        assert!(is_ip_or_cidr("2001:db8::/32"));
        assert!(!is_ip_or_cidr("10.0.0.0/33"));
        assert!(!is_ip_or_cidr("10.0.0.0/-1"));
        assert!(!is_ip_or_cidr("10.0.0.0/"));
        assert!(is_jail_name("oxploy-manual"));
        assert!(!is_jail_name("bad jail"));
        assert!(!is_jail_name(""));
        assert!(is_fingerprint(&format!("SHA256:{}", "a".repeat(43))));
        assert!(!is_fingerprint("SHA256:short"));
        assert!(!is_fingerprint(&"a".repeat(43)));
        assert!(is_terminal("pts/0"));
        assert!(is_terminal("tty1"));
        assert!(!is_terminal("pts/"));
        assert!(!is_terminal("../pts/0"));
    }
}
