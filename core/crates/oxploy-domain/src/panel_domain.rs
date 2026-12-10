//! The addresses the panel answers at (DOM-015, DOM-017), and the hosts a
//! proxy may get a certificate for on demand (DOM-016).
//!
//! The rules only, with no I/O.

use crate::managed_dns::normalize_host;

/// The suffix of the names nip.io resolves back to the address inside them.
pub const NIP_IO_SUFFIX: &str = "nip.io";

/// The name nip.io resolves at `address`: `1.2.3.4.nip.io`.
///
/// `None` for anything but an IPv4 address: nip.io spells an IPv6 one with
/// dashes in place of the colons, which this panel does not offer.
#[must_use]
pub fn nip_io_host(address: &str) -> Option<String> {
    let address = address.trim();
    address.parse::<std::net::Ipv4Addr>().is_ok().then(|| format!("{address}.{NIP_IO_SUFFIX}"))
}

/// Whether `address` is a nip.io name, whichever address it names.
#[must_use]
pub fn is_nip_io_host(address: &str) -> bool {
    let address = normalize_host(address);
    address.len() > NIP_IO_SUFFIX.len() + 1
        && address.ends_with(NIP_IO_SUFFIX)
        && address.as_bytes()[address.len() - NIP_IO_SUFFIX.len() - 1] == b'.'
}

/// The addresses the settings keep for the panel, each on its own.
#[must_use]
pub fn parse_stored_addresses(value: Option<&serde_json::Value>) -> Vec<String> {
    value.and_then(serde_json::Value::as_array).map_or_else(Vec::new, |entries| {
        entries.iter().filter_map(|entry| entry.as_str().map(normalize_host)).collect()
    })
}

/// The addresses the proxy routes to the panel.
///
/// A stored list is what they are, even where it is empty. NULL, as every row
/// saved before there was a list reads, leaves a panel with a domain at that
/// domain only, and one without at its nip.io name, which the server's IPv4
/// address gives (DOM-015). A server without one has no name to offer.
#[must_use]
pub fn panel_addresses(
    stored: Option<&[String]>,
    host: Option<&str>,
    server_ip: Option<&str>,
) -> Vec<String> {
    let mut addresses: Vec<String> = stored.map_or_else(
        || {
            let mut addresses: Vec<String> =
                host.map(normalize_host).filter(|host| !host.is_empty()).into_iter().collect();
            if addresses.is_empty()
                && let Some(nip_io) = server_ip.and_then(nip_io_host)
            {
                addresses.push(normalize_host(&nip_io));
            }
            addresses
        },
        |stored| stored.iter().filter(|a| !a.is_empty()).cloned().collect(),
    );
    addresses.retain(|address| !address.is_empty());
    let mut unique: Vec<String> = Vec::with_capacity(addresses.len());
    for address in addresses {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
}

/// Whether `pattern` names `host`: the same host, or a `*.` wildcard over
/// exactly one more label.
#[must_use]
pub fn host_matches(pattern: &str, host: &str) -> bool {
    let (pattern, host) = (normalize_host(pattern), normalize_host(host));
    pattern.strip_prefix("*.").map_or_else(
        || pattern == host,
        |suffix| {
            host.strip_suffix(suffix).is_some_and(|label| !label.is_empty() && !label.contains('.'))
        },
    )
}

/// Whether a proxy may get a certificate for `host` on demand (DOM-016).
///
/// Only a host the panel knows gets one: one that some `known` entry names,
/// exactly or through a wildcard. A name a wildcard host would stand for is
/// never allowed, and neither is anything that is not a name.
#[must_use]
pub fn on_demand_allowed(host: &str, known: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    let host = normalize_host(host);
    let is_name = host.len() <= 253
        && host.contains('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    is_name
        && !host.contains('*')
        && known.into_iter().any(|pattern| host_matches(pattern.as_ref(), &host))
}
