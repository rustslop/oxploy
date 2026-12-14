//! The DNS pre-check of the domains of a deploy (DOM-008).
//!
//! Before the proxy of a server asks for the certificate of a domain, its
//! host is resolved through the resolver of the host Oxploy runs on, and its
//! addresses are compared with those of the server. The verdict and its
//! wording are [`oxploy_domain::dns_check`].
//!
//! A domain is checked when the proxy of its server asks a certificate for
//! it: an enabled domain served over HTTPS whose certificate is Let's Encrypt's
//! on Traefik, and every enabled domain served over HTTPS on Caddy, which
//! manages a certificate for each of its sites. A server that routes through
//! no proxy of ours asks for none. A warning is written to the deploy log and
//! never stops the deploy.

use std::net::IpAddr;
use std::time::Duration;

use futures::future::join_all;
use oxploy_domain::dns_check::{DnsCheck, Lookup, ServerAddresses, check, uncheckable};
use oxploy_infra::db::entities::enums::CertificateType;
use oxploy_infra::db::entities::{compose, domain, server};
use oxploy_infra::db::services::core::{find_application_by_id, find_web_server_settings};
use oxploy_infra::db::services::infra::find_domains_by_application;
use oxploy_infra::server::is_local_server_id;
use oxploy_proxy::ProxyType;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use tracing::warn;

use crate::compose_builder::ComposeDomainInput;
use crate::proxy_routes::proxy_type_for_server;

/// How long one lookup may take.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// A domain row, as far as certificates go.
#[derive(Debug, Clone, Copy)]
pub struct CertificateDomain<'a> {
    /// Hostname, `*.example.com` for a wildcard.
    pub host: &'a str,
    /// Whether the domain is served over HTTPS.
    pub https: bool,
    /// Where its certificate comes from.
    pub certificate_type: CertificateType,
    /// Name of an ACME resolver the domain names.
    pub custom_cert_resolver: Option<&'a str>,
    /// Whether the domain is enabled.
    pub enabled: bool,
}

impl<'a> From<&'a domain::Model> for CertificateDomain<'a> {
    fn from(d: &'a domain::Model) -> Self {
        Self {
            host: d.host.trim(),
            https: d.https,
            certificate_type: d.certificate_type,
            custom_cert_resolver: d.custom_cert_resolver.as_deref(),
            enabled: d.enabled,
        }
    }
}

impl<'a> From<&'a ComposeDomainInput> for CertificateDomain<'a> {
    fn from(d: &'a ComposeDomainInput) -> Self {
        Self {
            host: d.host.trim(),
            https: d.https,
            certificate_type: d.certificate_type,
            custom_cert_resolver: d.custom_cert_resolver.as_deref(),
            enabled: d.enabled,
        }
    }
}

/// Whether the proxy of a server asks a certificate authority for the
/// certificate of a domain.
///
/// Traefik asks for a certificate of a router served over TLS when it comes
/// from Let's Encrypt, or from an uploaded one that names the `letsencrypt`
/// resolver, which `oxploy-traefik` writes as that resolver's router. Caddy
/// asks for one of every site it serves over HTTPS. A server that routes
/// through no proxy of ours asks for none.
#[must_use]
pub fn requests_certificate(proxy_type: ProxyType, domain: CertificateDomain<'_>) -> bool {
    if !domain.enabled || !domain.https {
        return false;
    }
    match proxy_type {
        ProxyType::Traefik => {
            domain.certificate_type == CertificateType::Letsencrypt
                || (domain.certificate_type == CertificateType::Custom
                    && domain.custom_cert_resolver == Some("letsencrypt"))
        }
        ProxyType::Caddy => true,
        ProxyType::None => false,
    }
}

/// Look a host up through the resolver of the host Oxploy runs on, once.
async fn resolve_host(host: &str) -> Lookup {
    match tokio::time::timeout(LOOKUP_TIMEOUT, tokio::net::lookup_host((host, 0))).await {
        Ok(Ok(addresses)) => {
            let mut found: Vec<IpAddr> = Vec::new();
            for address in addresses {
                let ip = address.ip();
                if !found.contains(&ip) {
                    found.push(ip);
                }
            }
            Lookup::Found(found)
        }
        Ok(Err(e)) => Lookup::Failed(e.to_string()),
        Err(_) => Lookup::Failed(format!(
            "the lookup took longer than {} seconds",
            LOOKUP_TIMEOUT.as_secs()
        )),
    }
}

/// The addresses of the server a domain is deployed on, as its DNS records
/// should point at (DOM-008).
///
/// The local host reads its `web_server_settings` row; a remote server its own.
/// An address that is a name is resolved like any other host. A managed DNS
/// record points at one of them (P09.S08).
///
/// # Errors
///
/// Never: a row that cannot be read leaves the server without addresses.
pub async fn server_addresses(db: &DatabaseConnection, server_id: Option<&str>) -> ServerAddresses {
    let configured = if is_local_server_id(server_id) {
        find_web_server_settings(db, "default").await.ok().flatten().and_then(|s| s.server_ip)
    } else {
        server::Entity::find_by_id(server_id.unwrap_or_default())
            .one(db)
            .await
            .ok()
            .flatten()
            .map(|s| s.ip_address)
    };
    let Some(configured) = configured.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()) else {
        return ServerAddresses::default();
    };
    let addresses = match configured.parse::<IpAddr>() {
        Ok(address) => vec![address],
        Err(_) => match resolve_host(&configured).await {
            Lookup::Found(addresses) => addresses,
            Lookup::Failed(reason) => {
                warn!(server = %configured, error = %reason, "the address of a server does not resolve; the DNS of its domains is not checked");
                Vec::new()
            }
        },
    };
    ServerAddresses { configured: Some(configured), addresses }
}

/// The result for one host: settled without a lookup when there is nothing to
/// look up or to compare with, and from its lookup otherwise.
async fn settle(host: &str, server: &ServerAddresses) -> DnsCheck {
    if let Some(result) = uncheckable(host, server) {
        return result;
    }
    check(host, &resolve_host(host).await, server)
}

/// The server a domain is deployed on: that of its application, or of its
/// compose. The local host when neither says.
///
/// # Errors
///
/// The row of the application or of the compose could not be read.
pub async fn domain_server(
    db: &DatabaseConnection,
    application_id: Option<&str>,
    compose_id: Option<&str>,
) -> Result<Option<String>, DbErr> {
    if let Some(id) = application_id {
        return Ok(find_application_by_id(db, id).await?.and_then(|a| a.server_id));
    }
    match compose_id {
        Some(id) => Ok(compose::Entity::find_by_id(id).one(db).await?.and_then(|c| c.server_id)),
        None => Ok(None),
    }
}

/// The DNS pre-check of a domain against the server it is deployed on.
///
/// `None` when the proxy of the server asks for no certificate of it.
pub async fn check_domain(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    domain: CertificateDomain<'_>,
) -> Option<DnsCheck> {
    if !requests_certificate(proxy_type_for_server(db, server_id).await, domain) {
        return None;
    }
    Some(settle(domain.host, &server_addresses(db, server_id).await).await)
}

/// Check the domains of a deploy against the server it deploys on, and write
/// each result to its log: a warning as `WARN: DNS check: ...`, the rest as
/// `DNS check: ...`.
///
/// Only a domain the proxy of the server asks a certificate for is looked up,
/// and all of them at once, so a resolver that does not answer costs one
/// timeout. A deploy without a log checks nothing.
pub async fn log_to_deploy(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    log_path: &str,
    domains: &[CertificateDomain<'_>],
) {
    let proxy_type = proxy_type_for_server(db, server_id).await;
    let checked: Vec<CertificateDomain<'_>> =
        domains.iter().copied().filter(|d| requests_certificate(proxy_type, *d)).collect();
    if checked.is_empty() {
        return;
    }
    let server = server_addresses(db, server_id).await;
    let results = join_all(checked.iter().map(|d| settle(d.host, &server))).await;
    for result in results {
        let line = if result.status.is_warning() {
            format!("WARN: DNS check: {}", result.message)
        } else {
            format!("DNS check: {}", result.message)
        };
        crate::deploy::append_log(&Some(log_path.to_owned()), &line).await;
    }
}

/// [`log_to_deploy`] for the domains of an application. Rows that cannot be
/// read are left out: the deploy goes on.
pub async fn log_application_domains(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    log_path: &str,
    application_id: &str,
) {
    let domains = match find_domains_by_application(db, application_id).await {
        Ok(domains) => domains,
        Err(e) => {
            warn!(application_id, error = %e, "the domains of an application could not be read; their DNS is not checked");
            return;
        }
    };
    let inputs: Vec<CertificateDomain<'_>> = domains.iter().map(CertificateDomain::from).collect();
    log_to_deploy(db, server_id, log_path, &inputs).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domain(
        https: bool,
        certificate_type: CertificateType,
        resolver: Option<&'static str>,
        enabled: bool,
    ) -> CertificateDomain<'static> {
        CertificateDomain {
            host: "app.example.com",
            https,
            certificate_type,
            custom_cert_resolver: resolver,
            enabled,
        }
    }

    #[test]
    fn dns_check_requests_certificate_matrix() {
        // Traefik asks only for Let's Encrypt (or the named letsencrypt resolver).
        assert!(requests_certificate(
            ProxyType::Traefik,
            domain(true, CertificateType::Letsencrypt, None, true)
        ));
        assert!(!requests_certificate(
            ProxyType::Traefik,
            domain(true, CertificateType::None, None, true)
        ));
        assert!(!requests_certificate(
            ProxyType::Traefik,
            domain(true, CertificateType::Custom, None, true)
        ));
        assert!(requests_certificate(
            ProxyType::Traefik,
            domain(true, CertificateType::Custom, Some("letsencrypt"), true)
        ));
        // Caddy asks for every HTTPS site; none asks for nothing.
        assert!(requests_certificate(
            ProxyType::Caddy,
            domain(true, CertificateType::None, None, true)
        ));
        assert!(!requests_certificate(
            ProxyType::Caddy,
            domain(false, CertificateType::Letsencrypt, None, true)
        ));
        assert!(!requests_certificate(
            ProxyType::None,
            domain(true, CertificateType::Letsencrypt, None, true)
        ));
        // A disabled domain is never checked.
        assert!(!requests_certificate(
            ProxyType::Caddy,
            domain(true, CertificateType::Letsencrypt, None, false)
        ));
    }

    #[tokio::test]
    async fn dns_check_unresolvable_name_reads_as_lookup_failed() {
        // A name that cannot resolve comes back from lookup_host as an
        // error (or, where a resolver answers NXDOMAIN as an empty
        // answer, as no addresses): either way it is a warning verdict,
        // never a silent pass.
        match resolve_host("no-such-host.invalid").await {
            Lookup::Failed(_) => {}
            Lookup::Found(addresses) => assert!(addresses.is_empty(), "{addresses:?}"),
        }
    }
}
