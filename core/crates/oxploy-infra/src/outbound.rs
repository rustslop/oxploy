//! The guard on addresses that users make the panel dial.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;

/// Why an outbound URL is not dialed. The text never repeats the URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The text is not a URL.
    #[error("it is not a URL")]
    NotAUrl,
    /// The scheme is neither http nor https.
    #[error("only http and https URLs can be used")]
    Scheme,
    /// The URL names no host.
    #[error("it names no host")]
    NoHost,
    /// The URL carries a user name or a password.
    #[error("the URL must not carry credentials")]
    Credentials,
    /// The host is a metadata, link-local, unspecified or multicast address.
    #[error("it points at a link-local, metadata or unspecified address")]
    Address,
}

const METADATA_NAMES: [&str; 4] =
    ["metadata.google.internal", "metadata.goog", "instance-data", "instance-data.ec2.internal"];

const ALIBABA_METADATA: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);
const AWS_METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);

fn refused_v4(ip: Ipv4Addr) -> bool {
    ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.octets()[0] == 0
        || ip == ALIBABA_METADATA
}

/// Whether an address is one the panel never dials. Loopback and private
/// networks are allowed: self-hosted services live there.
#[must_use]
pub fn refused_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => refused_v4(v4),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return false;
            }
            let segments = v6.segments();
            let embedded = match segments {
                [0, 0, 0, 0, 0, 0 | 0xffff, high, low]
                | [0x64, 0xff9b, 0, 0, 0, 0, high, low]
                | [0x2002, high, low, ..] => {
                    Some(Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)))
                }
                _ => None,
            };
            v6.is_unspecified()
                || v6.is_multicast()
                || (segments[0] & 0xffc0) == 0xfe80
                || v6 == AWS_METADATA_V6
                || embedded.is_some_and(refused_v4)
        }
    }
}

fn refused_host(host: &str) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if METADATA_NAMES.contains(&name.as_str()) {
        return true;
    }
    name.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok_and(refused_ip)
}

/// Check a parsed URL: scheme, credentials, and the host as written.
///
/// # Errors
///
/// The [`Refusal`] that applies.
pub fn check_parsed(url: &Url) -> Result<(), Refusal> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Refusal::Scheme);
    }
    let host = url.host_str().filter(|host| !host.is_empty()).ok_or(Refusal::NoHost)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Refusal::Credentials);
    }
    if refused_host(host) {
        return Err(Refusal::Address);
    }
    Ok(())
}

/// Parse and check a URL as a user wrote it.
///
/// # Errors
///
/// The [`Refusal`] that applies.
pub fn check_url(raw: &str) -> Result<Url, Refusal> {
    let url = Url::parse(raw.trim()).map_err(|_| Refusal::NotAUrl)?;
    check_parsed(&url)?;
    Ok(url)
}

#[derive(Debug)]
struct GuardedResolver;

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            let allowed: Vec<SocketAddr> =
                found.iter().copied().filter(|address| !refused_ip(address.ip())).collect();
            if allowed.is_empty() && !found.is_empty() {
                return Err(Box::new(Refusal::Address).into());
            }
            Ok(Box::new(allowed.into_iter()) as Addrs)
        })
    }
}

/// Finish a client that refuses guarded addresses, both for names it resolves
/// and for every redirect. It follows at most `redirects` redirects, none when
/// zero.
///
/// # Errors
///
/// What [`reqwest::ClientBuilder::build`] returns.
pub fn guarded_client(
    builder: reqwest::ClientBuilder,
    redirects: usize,
) -> Result<reqwest::Client, reqwest::Error> {
    let policy = if redirects == 0 {
        Policy::none()
    } else {
        Policy::custom(move |attempt| {
            if attempt.previous().len() > redirects {
                return attempt.error("too many redirects");
            }
            match check_parsed(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(refusal) => attempt.error(refusal),
            }
        })
    };
    builder.redirect(policy).dns_resolver(Arc::new(GuardedResolver)).build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_writing_a_metadata_address_is_refused() {
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "http://2852039166/",
            "http://0xa9fea9fe/",
            "http://0251.0376.0251.0376/",
            "http://169.254.43518/",
            "http://[::ffff:169.254.169.254]/",
            "http://[::ffff:a9fe:a9fe]:80/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "http://[fe80::1]/hook",
            "http://[fd00:ec2::254]/",
            "http://100.100.100.200/",
            "http://metadata.google.internal./computeMetadata/v1/",
            "http://METADATA.GOOGLE.INTERNAL/",
            "http://0.0.0.0/",
            "http://[::]/",
            "http://example.com@169.254.169.254/",
        ] {
            assert!(check_url(url).is_err(), "{url} is refused");
        }
    }

    #[test]
    fn public_and_self_hosted_targets_are_allowed() {
        for url in [
            "https://example.com:8443/x?y=a@b",
            "http://127.0.0.1:8080/hook",
            "http://192.168.1.20/",
            "http://[::1]:3000/",
            "http://[fd00::1]/hook",
            "http://ntfy.internal/topic",
        ] {
            assert!(check_url(url).is_ok(), "{url} is allowed");
        }
    }

    #[tokio::test]
    async fn a_redirect_to_a_refused_address_is_not_followed() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            let answer =
                "HTTP/1.1 302 Found\r\nLocation: http://[fe80::1]/\r\nContent-Length: 0\r\n\r\n";
            socket.write_all(answer.as_bytes()).await.expect("answer");
        });
        let client = guarded_client(reqwest::Client::builder().no_proxy(), 5).expect("client");
        let error = client.get(format!("http://{address}/")).send().await.expect_err("refused");
        assert!(error.is_redirect(), "{error:?}");
        server.await.expect("server");
    }
}
