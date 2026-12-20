//! The DNS pre-check of a domain (DOM-008).
//!
//! Before the proxy asks for the certificate of a host, the host is resolved
//! and its addresses are compared with those of the server it is deployed on.
//! A host that points elsewhere raises a warning and is never refused: a CDN
//! or another proxy may stand in front of the server.
//!
//! The verdict and its wording live here. The `dns_check` module of
//! `oxploy-jobs` makes the lookup and reads the address of the server.

#![warn(missing_docs)]

use std::net::IpAddr;

use serde::Serialize;
use utoipa::{PartialSchema, ToSchema};

use crate::cdn::{CdnProvider, detect_cdn};

impl PartialSchema for CdnProvider {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .enum_values(Some([
                "cloudflare",
                "cloudfront",
                "fastly",
                "bunnycdn",
                "arvancloud",
                "generic",
                "unknown",
            ]))
            .into()
    }
}

impl ToSchema for CdnProvider {}

/// What the lookup of a host returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// The addresses the host resolves to. Empty when it has no address
    /// record.
    Found(Vec<IpAddr>),
    /// The lookup itself failed, with the resolver's reason.
    Failed(String),
}

/// The addresses of the server a domain is deployed on, which its DNS records
/// should point at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerAddresses {
    /// What the server is configured as: an IP address or a name. `None` when
    /// nothing is set.
    pub configured: Option<String>,
    /// The address itself, or what the name resolves to. Empty when nothing is
    /// set or the name does not resolve.
    pub addresses: Vec<IpAddr>,
}

/// How a host stands against the server it is deployed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DnsCheckStatus {
    /// An address of the host is an address of the server.
    PointsToServer,
    /// The host has addresses, and none of them is the server's.
    PointsElsewhere,
    /// The host has no address record.
    NoRecord,
    /// The lookup failed, so the host could not be judged.
    LookupFailed,
    /// There was nothing to look up or to compare with.
    Skipped,
}

impl DnsCheckStatus {
    /// Whether the host does not point at the server, as far as this result
    /// can tell.
    #[must_use]
    pub const fn is_warning(self) -> bool {
        matches!(self, Self::PointsElsewhere | Self::NoRecord | Self::LookupFailed)
    }
}

/// The DNS pre-check of one host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DnsCheck {
    /// The host that was checked.
    pub host: String,
    /// How it stands.
    pub status: DnsCheckStatus,
    /// The addresses the host resolves to.
    #[schema(value_type = Vec<String>)]
    pub resolved: Vec<IpAddr>,
    /// The addresses of the server the host should point at.
    #[schema(value_type = Vec<String>)]
    pub expected: Vec<IpAddr>,
    /// The CDN one of the addresses belongs to, when one does.
    pub cdn: Option<CdnProvider>,
    /// What the result means.
    pub message: String,
    /// [`DnsCheck::message`] again when the result is a warning, else `None`.
    pub warning: Option<String>,
}

impl DnsCheck {
    /// A result for a host that resolves to nothing as far as this result
    /// says: only the server's addresses are known.
    fn without_lookup(
        host: &str,
        status: DnsCheckStatus,
        expected: Vec<IpAddr>,
        message: String,
    ) -> Self {
        let warning = status.is_warning().then(|| message.clone());
        Self {
            host: host.to_owned(),
            status,
            resolved: Vec::new(),
            expected,
            cdn: None,
            message,
            warning,
        }
    }
}

/// The result for a host that cannot be looked up against these addresses, or
/// `None` when it can be.
///
/// A wildcard host has no record of its own, and a server with no address
/// leaves nothing to compare with.
#[must_use]
pub fn uncheckable(host: &str, server: &ServerAddresses) -> Option<DnsCheck> {
    if server.addresses.is_empty() {
        let message = server.configured.as_ref().map_or_else(
            || {
                format!(
                    "{host} was not checked: this server has no address set. Set the server's IP and it will be checked."
                )
            },
            |configured| {
                format!(
                    "{host} was not checked: the address of this server ({configured}) does not resolve, so there is nothing to compare it with."
                )
            },
        );
        return Some(DnsCheck::without_lookup(host, DnsCheckStatus::Skipped, Vec::new(), message));
    }
    if host.starts_with("*.") {
        return Some(DnsCheck::without_lookup(
            host,
            DnsCheckStatus::Skipped,
            server.addresses.clone(),
            format!(
                "{host} is a wildcard host: it has no DNS record of its own, so it was not checked."
            ),
        ));
    }
    None
}

/// The result for a host from what its lookup found.
///
/// One address of the host that is the server's is enough: the others may
/// belong to a CDN or a second server.
#[must_use]
pub fn check(host: &str, lookup: &Lookup, server: &ServerAddresses) -> DnsCheck {
    let expected = server.addresses.clone();
    let target = list(&expected);
    let record = record_of(&expected);
    let as_it_is = "as it is, the certificate may not be issued and the site will not open here";
    match lookup {
        Lookup::Failed(reason) => DnsCheck::without_lookup(
            host,
            DnsCheckStatus::LookupFailed,
            expected,
            format!(
                "{host} could not be resolved from here: {reason}. Unless a CDN or another proxy in front of this server answers for it, its {record} must point at {target}: {as_it_is}."
            ),
        ),
        Lookup::Found(resolved) if resolved.is_empty() => DnsCheck::without_lookup(
            host,
            DnsCheckStatus::NoRecord,
            expected,
            format!("{host} has no A or AAAA record. Point its {record} at {target}: {as_it_is}."),
        ),
        Lookup::Found(resolved) => {
            let here = resolved
                .iter()
                .filter(|a| server.addresses.contains(a))
                .copied()
                .collect::<Vec<_>>();
            if !here.is_empty() {
                return DnsCheck {
                    host: host.to_owned(),
                    status: DnsCheckStatus::PointsToServer,
                    resolved: resolved.clone(),
                    expected,
                    cdn: None,
                    message: format!("{host} resolves to {}, this server's address.", list(&here)),
                    warning: None,
                };
            }
            let cdn = resolved.iter().find_map(|a| {
                let provider = detect_cdn(&a.to_string());
                (provider != CdnProvider::Unknown).then_some(provider)
            });
            let cdn_note =
                cdn.map_or_else(String::new, |p| format!(", an address of {},", p.display_name()));
            let advice = cdn.map_or_else(
                || {
                    format!(
                        "Point its {record} at {target}: {as_it_is}. This is fine only behind a CDN or another proxy that forwards to this server."
                    )
                },
                |provider| {
                    format!(
                        "That is right when {} forwards to this server; otherwise point its {record} at {target}: {as_it_is}.",
                        provider.display_name()
                    )
                },
            );
            let message = format!(
                "{host} resolves to {}{cdn_note} and not to this server ({target}). {advice}",
                list(resolved)
            );
            DnsCheck {
                host: host.to_owned(),
                status: DnsCheckStatus::PointsElsewhere,
                resolved: resolved.clone(),
                expected,
                cdn,
                warning: Some(message.clone()),
                message,
            }
        }
    }
}

/// `1.2.3.4`, `1.2.3.4 and 2001:db8::1`, or `1.2.3.4, 5.6.7.8 and 9.10.11.12`.
fn list(addrs: &[IpAddr]) -> String {
    match addrs {
        [] => String::new(),
        [one] => one.to_string(),
        [first, last] => format!("{first} and {last}"),
        [rest @ .., last] => format!(
            "{} and {last}",
            rest.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// The DNS record that points a host at the server's addresses: an `A record`
/// or an `AAAA record`, the two when the server has both kinds.
fn record_of(expected: &[IpAddr]) -> &'static str {
    if expected.iter().all(|a| a.is_ipv4()) {
        "A record"
    } else if expected.iter().all(|a| a.is_ipv6()) {
        "AAAA record"
    } else {
        "A or AAAA record"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn server() -> ServerAddresses {
        ServerAddresses {
            configured: Some("203.0.113.7".to_owned()),
            addresses: vec![Ipv4Addr::new(203, 0, 113, 7).into()],
        }
    }

    #[test]
    fn dns_check_points_to_server() {
        let found = check(
            "app.example.com",
            &Lookup::Found(vec![Ipv4Addr::new(203, 0, 113, 7).into()]),
            &server(),
        );
        assert_eq!(found.status, DnsCheckStatus::PointsToServer);
        assert!(found.warning.is_none());
    }

    #[test]
    fn dns_check_points_elsewhere_warns() {
        let found = check(
            "app.example.com",
            &Lookup::Found(vec![Ipv4Addr::new(198, 51, 100, 9).into()]),
            &server(),
        );
        assert_eq!(found.status, DnsCheckStatus::PointsElsewhere);
        assert!(found.warning.is_some());
        assert!(found.message.contains("198.51.100.9"));
    }

    #[test]
    fn dns_check_no_record_warns() {
        let found = check("app.example.com", &Lookup::Found(vec![]), &server());
        assert_eq!(found.status, DnsCheckStatus::NoRecord);
        assert!(found.warning.is_some());
    }

    #[test]
    fn dns_check_lookup_failed_warns() {
        let found = check("app.example.com", &Lookup::Failed("no such host".to_owned()), &server());
        assert_eq!(found.status, DnsCheckStatus::LookupFailed);
        assert!(found.warning.is_some());
    }

    #[test]
    fn dns_check_wildcard_and_no_server_address_are_skipped() {
        let wild = uncheckable("*.example.com", &server());
        assert_eq!(wild.map(|c| c.status), Some(DnsCheckStatus::Skipped));
        let none = uncheckable("app.example.com", &ServerAddresses::default());
        assert_eq!(none.map(|c| c.status), Some(DnsCheckStatus::Skipped));
        assert!(uncheckable("app.example.com", &server()).is_none());
    }
}
