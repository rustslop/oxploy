//! Delivery profiles (P25.S04, EDG-007/EDG-008): how a domain's traffic
//! reaches the server — directly, through the Cloudflare Tunnel of the
//! server (DNS-008), or through another ingress connector the operator
//! runs (Tailscale Funnel, ngrok, or a custom upstream URL).
//!
//! The profile is stored on the domain row; the check that says whether
//! the choice works (DNS resolves here, the tunnel connector runs, the
//! connector upstream answers) lives in the API router.

use serde::{Deserialize, Serialize};

/// How a domain's traffic reaches its app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryProfile {
    /// The domain resolves to the server and the proxy serves it there.
    Direct,
    /// Cloudflare Tunnel: the domain is a proxied record at Cloudflare
    /// and `cloudflared` on the server carries the traffic in.
    Tunnel,
    /// Another ingress connector carries the traffic: see
    /// [`ConnectorKind`].
    Connector,
}

impl DeliveryProfile {
    /// The lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            DeliveryProfile::Direct => "direct",
            DeliveryProfile::Tunnel => "tunnel",
            DeliveryProfile::Connector => "connector",
        }
    }

    /// Parse a wire name.
    #[must_use]
    pub fn parse(value: &str) -> Option<DeliveryProfile> {
        match value {
            "direct" => Some(DeliveryProfile::Direct),
            "tunnel" => Some(DeliveryProfile::Tunnel),
            "connector" => Some(DeliveryProfile::Connector),
            _ => None,
        }
    }
}

/// An ingress connector beyond the Cloudflare Tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorKind {
    /// The Cloudflare Tunnel connector (`cloudflared`) on the server.
    CloudflareTunnel,
    /// Tailscale Funnel on the server.
    Tailscale,
    /// An ngrok agent tunnel.
    Ngrok,
    /// Any other connector, named by its upstream URL.
    Custom,
}

impl ConnectorKind {
    /// The lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ConnectorKind::CloudflareTunnel => "cloudflare_tunnel",
            ConnectorKind::Tailscale => "tailscale",
            ConnectorKind::Ngrok => "ngrok",
            ConnectorKind::Custom => "custom",
        }
    }

    /// Parse a wire name.
    #[must_use]
    pub fn parse(value: &str) -> Option<ConnectorKind> {
        match value {
            "cloudflare_tunnel" => Some(ConnectorKind::CloudflareTunnel),
            "tailscale" => Some(ConnectorKind::Tailscale),
            "ngrok" => Some(ConnectorKind::Ngrok),
            "custom" => Some(ConnectorKind::Custom),
            _ => None,
        }
    }
}

/// Validate a (profile, connector, upstream) triple on write. Returns
/// the offence as one sentence, or `None` when the choice is coherent.
#[must_use]
pub fn validate_delivery(
    profile: DeliveryProfile,
    connector: Option<ConnectorKind>,
    upstream: Option<&str>,
) -> Option<String> {
    match profile {
        DeliveryProfile::Direct => {
            if connector.is_some() {
                return Some("the direct profile takes no connector".to_owned());
            }
        }
        DeliveryProfile::Tunnel => {
            if connector.is_some_and(|k| k != ConnectorKind::CloudflareTunnel) {
                return Some("the tunnel profile is the Cloudflare Tunnel connector".to_owned());
            }
        }
        DeliveryProfile::Connector => match connector {
            None => return Some("the connector profile needs a connector kind".to_owned()),
            Some(ConnectorKind::Custom) => {
                let upstream = upstream.map(str::trim).filter(|u| !u.is_empty());
                return match upstream {
                    Some(u)
                        if (u.starts_with("http://") || u.starts_with("https://"))
                            && !u.contains(char::is_whitespace) =>
                    {
                        None
                    }
                    _ => Some("a custom connector needs an http(s) upstream URL".to_owned()),
                };
            }
            Some(_) => {}
        },
    }
    if let Some(u) = upstream.map(str::trim).filter(|u| !u.is_empty())
        && !(u.starts_with("http://") || u.starts_with("https://"))
    {
        return Some("the connector upstream must be an http(s) URL".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_and_kinds_round_trip() {
        for p in [DeliveryProfile::Direct, DeliveryProfile::Tunnel, DeliveryProfile::Connector] {
            assert_eq!(DeliveryProfile::parse(p.as_str()), Some(p));
        }
        for k in [
            ConnectorKind::CloudflareTunnel,
            ConnectorKind::Tailscale,
            ConnectorKind::Ngrok,
            ConnectorKind::Custom,
        ] {
            assert_eq!(ConnectorKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(DeliveryProfile::parse("pigeon"), None);
    }

    #[test]
    fn coherent_choices_pass_and_incoherent_fail() {
        assert_eq!(validate_delivery(DeliveryProfile::Direct, None, None), None);
        assert_eq!(
            validate_delivery(DeliveryProfile::Direct, Some(ConnectorKind::Ngrok), None),
            Some("the direct profile takes no connector".to_owned())
        );
        assert_eq!(validate_delivery(DeliveryProfile::Tunnel, None, None), None);
        assert_eq!(
            validate_delivery(DeliveryProfile::Tunnel, Some(ConnectorKind::CloudflareTunnel), None),
            None
        );
        assert!(
            validate_delivery(DeliveryProfile::Tunnel, Some(ConnectorKind::Tailscale), None)
                .is_some()
        );
        assert!(validate_delivery(DeliveryProfile::Connector, None, None).is_some());
        assert_eq!(
            validate_delivery(
                DeliveryProfile::Connector,
                Some(ConnectorKind::Custom),
                Some("https://relay.example.com")
            ),
            None
        );
        assert!(
            validate_delivery(DeliveryProfile::Connector, Some(ConnectorKind::Custom), None)
                .is_some()
        );
        assert!(
            validate_delivery(
                DeliveryProfile::Connector,
                Some(ConnectorKind::Custom),
                Some("ftp://x")
            )
            .is_some()
        );
        assert_eq!(
            validate_delivery(DeliveryProfile::Connector, Some(ConnectorKind::Ngrok), None),
            None
        );
    }
}
