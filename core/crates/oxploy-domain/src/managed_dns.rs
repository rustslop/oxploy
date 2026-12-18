//! Managed DNS records (P09.S08).
//!
//! When a domain is saved and a zone of a configured DNS provider covers its
//! host, Oxploy makes the record that points the host at the server. This
//! module holds the rules of that, with no I/O: which host can have a record,
//! which record type a value needs, what counts as the same value, which
//! addresses may be published, which zone covers a host, the comment that
//! proves a record is Oxploy's, and how each attempt ended.
//!
//! A record Oxploy did not make is never changed or deleted: it is only
//! referenced, and only while some domain uses its host.

use std::net::IpAddr;

use serde::Serialize;
use utoipa::ToSchema;

/// The start of the comment Oxploy leaves on every record it creates. A
/// record without it is not Oxploy's, however its row reads.
pub const OWNERSHIP_COMMENT_PREFIX: &str = "managed-by: oxploy";

/// The comment that marks the record `record_id` as made by Oxploy.
#[must_use]
pub fn ownership_comment(record_id: &str) -> String {
    format!("{OWNERSHIP_COMMENT_PREFIX} {record_id}")
}

/// A host as DNS and the provider write it: lowercase, without a trailing dot.
#[must_use]
pub fn normalize_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Whether a record can be made for a host: a wildcard never gets one, and a
/// host needs at least two labels of letters, digits and hyphens.
#[must_use]
pub fn is_manageable(host: &str) -> bool {
    let host = normalize_host(host);
    if host.is_empty() || host.len() > 253 || host.contains('*') {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }) && host.contains('.')
}

/// The type of a record, from what it points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordType {
    /// An IPv4 address.
    A,
    /// An IPv6 address.
    Aaaa,
    /// A name.
    Cname,
}

impl RecordType {
    /// The name the provider writes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
            Self::Cname => "CNAME",
        }
    }
}

/// The type a record with the content `content` needs.
#[must_use]
pub fn record_type(content: &str) -> RecordType {
    match parse_address(content) {
        Some(IpAddr::V4(_)) => RecordType::A,
        Some(IpAddr::V6(_)) => RecordType::Aaaa,
        None => RecordType::Cname,
    }
}

fn parse_address(content: &str) -> Option<IpAddr> {
    content.trim().trim_end_matches('.').trim_start_matches('[').trim_end_matches(']').parse().ok()
}

/// Whether two contents name the same address or the same name, so that a
/// record that is already right is kept rather than made twice.
#[must_use]
pub fn same_content(left: &str, right: &str) -> bool {
    match (parse_address(left), parse_address(right)) {
        (Some(left), Some(right)) => left.to_canonical() == right.to_canonical(),
        _ => normalize_host(left) == normalize_host(right),
    }
}

/// Whether an address may be published in a public DNS record.
///
/// Private, loopback, link-local, shared (100.64.0.0/10), reserved and
/// documentation addresses are not: the record could not be reached, and the
/// address is not the server's public one.
#[must_use]
pub fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || a == 0
                || a >= 240
                || (a == 100 && b & 0xc0 == 64)
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && b & 0xfe == 18))
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            v6.to_ipv4().map_or_else(
                || {
                    let [first, second, ..] = v6.segments();
                    !(v6.is_unique_local()
                        || v6.is_unicast_link_local()
                        || (first == 0x2001 && second == 0x0db8)
                        || (first == 0x0100 && second == 0))
                },
                |v4| is_public_address(IpAddr::V4(v4)),
            )
        }
    }
}

/// The public addresses among `addresses`, IPv4 before IPv6, each once.
#[must_use]
pub fn public_addresses(addresses: &[IpAddr]) -> Vec<IpAddr> {
    let mut public: Vec<IpAddr> = Vec::new();
    for &address in addresses {
        if is_public_address(address) && !public.contains(&address) {
            public.push(address);
        }
    }
    public.sort_by_key(|address| matches!(address, IpAddr::V6(_)));
    public
}

/// Whether `host` is the zone `zone` itself or a name under it.
#[must_use]
pub fn zone_covers(zone: &str, host: &str) -> bool {
    let zone = normalize_host(zone);
    let host = normalize_host(host);
    host == zone || host.ends_with(&format!(".{zone}"))
}

/// The zones covering `host` whose name is the longest.
///
/// So `app.staging.example.com` goes to `staging.example.com` and not to
/// `example.com` when both are zones. More than one only when two providers
/// hold the same zone.
#[must_use]
pub fn longest_covering<'a>(zones: impl IntoIterator<Item = &'a str>, host: &str) -> Vec<&'a str> {
    let covering: Vec<&'a str> = zones.into_iter().filter(|zone| zone_covers(zone, host)).collect();
    let longest = covering.iter().map(|zone| normalize_host(zone).len()).max();
    longest.map_or_else(Vec::new, |longest| {
        covering.into_iter().filter(|zone| normalize_host(zone).len() == longest).collect()
    })
}

/// How the DNS record of a saved or removed domain stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManagedDnsStatus {
    /// The record was made at the provider.
    Created,
    /// A record Oxploy made pointed at an address the server no longer has;
    /// it was changed to point at the server as it is now.
    Updated,
    /// A record with the wanted content was already there and is tracked now.
    Adopted,
    /// The domain was added to a record Oxploy already tracks.
    Referenced,
    /// A record with another value is there. It was left alone.
    Conflict,
    /// The record was deleted at the provider.
    Deleted,
    /// The record was already gone. It is no longer tracked.
    AlreadyGone,
    /// The record was changed by hand since Oxploy made it. It was left
    /// alone and is no longer tracked.
    ChangedExternally,
    /// The record was made by hand. It was left alone and is no longer
    /// tracked.
    NotOwned,
    /// Other domains still use the record. The reference went, the record
    /// stays.
    InUse,
    /// The provider did not answer or refused, so the host does not stand as
    /// it should; the message says what is there.
    Failed,
    /// Nothing was done, for the reason in the message.
    Skipped,
}

/// What became of the DNS record of a host when its domain was saved or
/// removed. It is reported and logged, never a reason to refuse the domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ManagedDns {
    /// The host the record answers for.
    pub host: String,
    /// How it stands.
    pub status: ManagedDnsStatus,
    /// What happened, in a sentence.
    pub message: String,
    /// The name of the DNS provider, when one was chosen.
    pub provider: Option<String>,
    /// The zone the record is in, when one covers the host.
    pub zone: Option<String>,
    /// The record's type.
    pub record_type: Option<RecordType>,
    /// The record's content: the address written, or the value found.
    pub content: Option<String>,
    /// Whether Oxploy created the record.
    pub owned: Option<bool>,
}

impl ManagedDns {
    /// A result that says nothing was done and why.
    #[must_use]
    pub fn skipped(host: &str, reason: impl Into<String>) -> Self {
        Self {
            host: normalize_host(host),
            status: ManagedDnsStatus::Skipped,
            message: reason.into(),
            provider: None,
            zone: None,
            record_type: None,
            content: None,
            owned: None,
        }
    }
}

/// Where a Domain Connect apply URL sends a host: the zone it is in and the
/// part before it, empty for the zone itself (`app.example.com` in
/// `example.com` is `("example.com", "app")`).
///
/// A zone that is known to cover the host names it exactly. Without one, the
/// last two labels are taken for the zone, which splits a host under a
/// multi-part public suffix (`app.example.co.uk`) in the wrong place; the
/// provider then asks for the right zone itself.
///
/// `None` for a host that has no zone in it.
#[must_use]
pub fn split_host(host: &str, known_zone: Option<&str>) -> Option<(String, String)> {
    let host = normalize_host(host);
    let last_two = || {
        let mut labels = host.split('.').rev();
        Some(format!("{}.{}", labels.next()?, labels.next()?))
    };
    let zone =
        known_zone.filter(|zone| zone_covers(zone, &host)).map(normalize_host).or_else(last_two)?;
    let prefix = host.strip_suffix(&zone)?.trim_end_matches('.').to_owned();
    Some((zone, prefix))
}
