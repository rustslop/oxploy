//! Caddy rendering of the proxy-neutral [`ProxyAppRoutes`] (D-08): one
//! Caddyfile per application, imported by the main Caddyfile, with no Docker
//! label involved.
//!
//! Everything a domain asks of a route becomes an ordinary Caddyfile
//! directive: a site block per host and scheme, one `handle` per route, and
//! inside it a `route` block, which runs its directives in the order they are
//! written, in the same order Traefik chains its middlewares. An option the
//! feature-support table does not list for Caddy is refused with
//! [`ProxyError::Unsupported`] instead of being left out.
//!
//! Forward auth (P09.S04) is the `forward_auth` directive in the route's
//! block, and needs the auth service of the server: without one, a protected
//! route is refused like an unsupported option.
//!
//! The application's own options (P09.S03) sit at the site level, where
//! Caddy's directive order runs them before any `handle`: the `www.` redirect
//! as a `redir`, gzip as `encode`. Force HTTPS writes the plain-HTTP site of
//! each host also served over HTTPS as one `redir` with a `301`, which takes
//! the place of the `308` Caddy would send by itself, and the added prefix is
//! a `rewrite` after the route's own strip and internal path.
//!
//! The primary domain (DOM-018) is served, and every other domain of the
//! application answers with a `301` to it, path and query kept. A site under
//! a wildcard host gets its certificates on demand, which the ask endpoint of
//! the main Caddyfile lets it for known hosts only (DOM-016).
//!
//! An uploaded certificate is served only by a domain that names it: the
//! site block of the domain gets `tls <cert> <key>`, pointing at the files
//! the Caddy container mounts (PRX-023). A `custom` domain served over HTTPS
//! that names none is refused, as it cannot be served; one over plain HTTP is
//! served no certificate, so its `http://` site is written without a `tls`
//! line (PRX-030).
//!
//! On a server whose traffic analytics are on, every site it writes, the
//! redirect and `404` sites included, logs its requests as JSON into one file
//! (OBS-025), which the panel reads: [`ProxyAppRoutes::access_log`] says so.

use std::fmt::Write as _;
use std::path::PathBuf;

use oxploy_proxy::{
    CERTIFICATE_CHAIN_FILE, CERTIFICATE_KEY_FILE, ProxyAppRoutes, ProxyCertificate,
    ProxyConfigFile, ProxyError, ProxyFeature, ProxyForwardAuth, ProxyRoute, ProxyType,
};

/// Where the Caddy container finds the directory the host mounts at
/// `{data_dir}/caddy`.
pub const CONTAINER_CONFIG_DIR: &str = "/etc/caddy";

/// Where the Caddy container finds the uploaded certificates, which the host
/// keeps under `{data_dir}/traefik/certificates`, mounted read-only (PRX-023).
pub const CONTAINER_CERTIFICATES_DIR: &str = "/etc/oxploy/certificates";

/// The file the Caddy container starts from.
pub const CONTAINER_CADDYFILE: &str = "/etc/caddy/Caddyfile";

/// The command that makes the running Caddy read its files again. It goes
/// through the admin API, which the main Caddyfile keeps on the container's
/// own loopback.
///
/// `--force`: a plain reload with an unchanged configuration keeps
/// the certificates already loaded, so a replaced uploaded
/// certificate (same paths, new contents) would keep being served
/// (live on `certificate_update`).
pub const RELOAD_COMMAND: &str =
    "caddy reload --force --config /etc/caddy/Caddyfile --adapter caddyfile";

/// The name of the file a site writes its access log to (OBS-025), in the
/// directory the container mounts at [`CONTAINER_CONFIG_DIR`]: on the host it
/// is `{data_dir}/caddy/access.log`.
pub const ACCESS_LOG_FILE: &str = "access.log";

/// The port the admin API listens on inside the Caddy container, where the
/// main Caddyfile keeps it.
pub const ADMIN_PORT: u16 = 2019;

/// The command the watchdog runs inside the proxy container (PRX-019): it
/// ends with `0` while the admin API answers on the container's loopback,
/// which only happens while Caddy itself serves.
pub const PROBE_COMMAND: &str = "wget -qO- -T 5 http://127.0.0.1:2019/config/";

/// bcrypt cost of a basic-auth hash. Caddy's `basic_auth` reads bcrypt only.
const HASH_COST: u32 = 10;

/// Render the routes into `caddy/sites/{app}.caddy`.
///
/// # Errors
///
/// [`ProxyError::Unsupported`] for an option Caddy cannot honour,
/// [`ProxyError::InvalidConfig`] for a value that cannot be written as a
/// Caddyfile token.
pub fn render_app_routes(routes: &ProxyAppRoutes) -> Result<Vec<ProxyConfigFile>, ProxyError> {
    let mut out = String::new();
    // The hosts whose plain-HTTP site is already the force-HTTPS redirect.
    let mut redirected: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < routes.routes.len() {
        // One site block per host and scheme: every route of it follows.
        let site = &routes.routes[i];
        let address = site_address(site)?;
        let end = routes
            .routes
            .iter()
            .skip(i)
            .position(|r| site_address(r).ok().as_deref() != Some(address.as_str()))
            .map_or(routes.routes.len(), |n| i + n);
        let certificate = if site.https { site_certificate(&routes.routes[i..end])? } else { None };

        // Force HTTPS: a host served over HTTPS has its plain-HTTP site
        // answer with the redirect, and gets one when it has no such site.
        if routes.options.force_https
            && routes.routes.iter().any(|r| r.https && r.host == site.host)
        {
            if !redirected.contains(&site.host.as_str()) {
                write_force_https_site(&mut out, &site.host, routes.access_log);
                redirected.push(site.host.as_str());
            }
            if !site.https {
                i = end;
                continue;
            }
        }

        out.push_str(&address);
        out.push_str(" {\n");
        if routes.access_log {
            out.push_str(&log_directive());
        }
        // A secondary domain only sends its requests to the primary one.
        if let Some(target) = routes.primary_redirect(site) {
            let _ = writeln!(out, "\tredir {target}{{uri}} 301");
            write_tls(&mut out, site, certificate)?;
            out.push_str("}\n\n");
            i = end;
            continue;
        }
        write_tls(&mut out, site, certificate)?;
        if let Some(target) = routes.options.www_target(&site.host) {
            let scheme = if site.https { "https" } else { "http" };
            let _ = writeln!(out, "\tredir {scheme}://{target}{{uri}} 301");
        }
        if routes.options.gzip {
            out.push_str("\tencode gzip\n");
        }
        redirect_matchers(routes, &mut out)?;
        for route in &routes.routes[i..end] {
            out.push_str(&render_route(route, routes)?);
        }
        out.push_str("}\n\n");
        i = end;
    }
    write_disabled_sites(routes, &mut out)?;
    if out.is_empty() {
        // No enabled domain: nothing is served, and nothing is written that
        // Caddy could not load.
        out.push_str("# no enabled domain\n");
    }
    Ok(vec![ProxyConfigFile { path: app_route_file(&routes.app_name), content: out.into_bytes() }])
}

/// The uploaded certificate a site is served with, when its domains name one
/// (PRX-023). Every route of the site answers the same address, so they have
/// to name the same certificate.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when two routes of the site name different
/// certificates, or one names an id that cannot be a path.
fn site_certificate(routes: &[ProxyRoute]) -> Result<Option<&str>, ProxyError> {
    let Some(first) = routes.first() else {
        return Ok(None);
    };
    let named = first.uploaded_certificate();
    if routes.iter().skip(1).any(|r| r.uploaded_certificate() != named) {
        return Err(ProxyError::InvalidConfig(format!(
            "the domains of {} name different uploaded certificates",
            first.host
        )));
    }
    if let Some(id) = named {
        check_certificate_id(id)?;
    }
    Ok(named)
}

/// Whether an id can be put in the `tls` line: letters, digits, `-` and `_`
/// only, so it cannot end the path early. The id of a certificate row is a
/// ULID.
fn check_certificate_id(id: &str) -> Result<(), ProxyError> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        return Ok(());
    }
    Err(ProxyError::InvalidConfig(format!("invalid certificate id '{id}'")))
}

/// The `tls` directive of a site served over HTTPS (PRX-023).
///
/// It is the uploaded certificate its domain names, else certificates on
/// demand under a wildcard host (DOM-016): Caddy cannot name the hosts under
/// the wildcard in advance, so it gets each one's certificate at the
/// handshake, after the ask endpoint of the global options said the panel
/// knows the name. A site over plain HTTP gets none.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a certificate id that cannot be a path.
fn write_tls(
    out: &mut String,
    site: &ProxyRoute,
    certificate: Option<&str>,
) -> Result<(), ProxyError> {
    if !site.https {
        return Ok(());
    }
    if let Some(id) = certificate {
        return write_uploaded_certificate(out, id);
    }
    if site.host.starts_with("*.") {
        out.push_str("\ttls {\n\t\ton_demand\n\t}\n");
    }
    Ok(())
}

/// `tls <cert> <key>`: the files of an uploaded certificate, as the Caddy
/// container finds them (PRX-023).
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a certificate id that cannot be a path.
fn write_uploaded_certificate(out: &mut String, certificate_id: &str) -> Result<(), ProxyError> {
    check_certificate_id(certificate_id)?;
    let dir = format!("{CONTAINER_CERTIFICATES_DIR}/{certificate_id}");
    let _ = writeln!(out, "\ttls {dir}/{CERTIFICATE_CHAIN_FILE} {dir}/{CERTIFICATE_KEY_FILE}");
    Ok(())
}

/// The plain-HTTP site of a host under the force-HTTPS option: a `301` to
/// the same address over HTTPS, written with its code, since Caddy's
/// `permanent` would send a `308`.
fn write_force_https_site(out: &mut String, host: &str, access_log: bool) {
    let log = if access_log { log_directive() } else { String::new() };
    let _ = writeln!(out, "http://{host} {{\n{log}\tredir https://{{host}}{{uri}} 301\n}}\n");
}

/// The `log` directive of a site whose server counts its access log
/// (OBS-025): every request of the site, as JSON, into one file of the
/// directory the container mounts, which is `{data_dir}/caddy/access.log` on
/// the host.
///
/// The entry is that of `format json`, with the headers of the request left
/// out: they carry cookies and tokens, and nothing is counted of them. That
/// takes the `filter` encoder of Caddy 2.8 and later around the `json` one.
#[must_use]
fn log_directive() -> String {
    let mut out = String::from("\tlog {\n");
    let _ = writeln!(out, "\t\toutput file {CONTAINER_CONFIG_DIR}/{ACCESS_LOG_FILE}");
    out.push_str("\t\tformat filter {\n");
    out.push_str("\t\t\twrap json\n");
    out.push_str("\t\t\trequest>headers delete\n");
    out.push_str("\t\t}\n");
    out.push_str("\t}\n");
    out
}

/// The sites of the disabled domains (P09.S05), which answer `404`.
///
/// An address no site block takes gets no `404` from Caddy by promise, so one
/// site is written for each address of a disabled host: always the plain-HTTP
/// one, and the HTTPS one when the domain was served over HTTPS, with the
/// certificate Caddy already manages for it, or the one the domain names
/// (PRX-023). An address an enabled route serves is left to it, under the
/// force-HTTPS option the plain-HTTP address of a host served over HTTPS is
/// the redirect, and two disabled rows of one address share one site.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a host or a certificate id that cannot be
/// written as it is.
fn write_disabled_sites(routes: &ProxyAppRoutes, out: &mut String) -> Result<(), ProxyError> {
    let mut written: Vec<String> = Vec::new();
    for disabled in &routes.disabled_hosts {
        if !valid_host(&disabled.host) {
            return Err(ProxyError::InvalidConfig(format!("invalid host '{}'", disabled.host)));
        }
        let served =
            |https: bool| routes.routes.iter().any(|r| r.host == disabled.host && r.https == https);
        let redirects_to_https = routes.options.force_https
            && routes.routes.iter().any(|r| r.host == disabled.host && r.https);
        let mut addresses = Vec::new();
        if !served(false) && !redirects_to_https {
            addresses.push(format!("http://{}", disabled.host));
        }
        if disabled.https && !served(true) {
            addresses.push(disabled.host.clone());
        }
        for address in addresses {
            if written.contains(&address) {
                continue;
            }
            written.push(address.clone());
            out.push_str(&address);
            out.push_str(" {\n");
            if routes.access_log {
                out.push_str(&log_directive());
            }
            if address == disabled.host
                && let Some(id) = disabled.certificate_id.as_deref()
            {
                write_uploaded_certificate(out, id)?;
            }
            out.push_str("\trespond 404\n}\n");
        }
    }
    Ok(())
}

/// The Caddyfile token for one argument value.
///
/// Backticks take their content literally, which a regular expression with
/// backslashes needs. A value holding a backtick goes into double quotes,
/// where Caddy keeps a backslash unless it is the escape of a quote; a
/// backslash that stands before a quote in the value cannot be said there, so
/// it is refused.
fn token(value: &str) -> Result<String, ProxyError> {
    if !value.contains('`') {
        return Ok(format!("`{value}`"));
    }
    if value.contains("\\\"") {
        return Err(ProxyError::InvalidConfig(
            "a value cannot hold a backtick and a backslash before a quote at once".to_owned(),
        ));
    }
    Ok(format!("\"{}\"", value.replace('"', "\\\"")))
}

/// Whether a host is written as it is: letters, digits, `.`, `-`, `_` and
/// `*` only, so it cannot end the site address early. Which of those make a
/// hostname is decided before the row is stored (`validate_host`).
fn valid_host(host: &str) -> bool {
    host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*'))
}

/// `example.com` over HTTPS, `http://example.com` over plain HTTP: without
/// the scheme Caddy would serve the site over HTTPS and redirect HTTP to it.
fn site_address(route: &ProxyRoute) -> Result<String, ProxyError> {
    if !valid_host(&route.host) {
        return Err(ProxyError::InvalidConfig(format!("invalid host '{}'", route.host)));
    }
    Ok(if route.https { route.host.clone() } else { format!("http://{}", route.host) })
}

/// Require a feature of the table, or say it is not Caddy's.
fn require(supported: bool, feature: ProxyFeature) -> Result<(), ProxyError> {
    if supported {
        Ok(())
    } else {
        Err(ProxyError::Unsupported(feature.as_str(), ProxyType::Caddy))
    }
}

/// One `handle` block: the route's matcher, then what happens to a request
/// that matched, in the order Traefik chains them.
fn render_route(route: &ProxyRoute, routes: &ProxyAppRoutes) -> Result<String, ProxyError> {
    require(route.custom_entrypoint.is_none(), ProxyFeature::CustomEntrypoint)?;
    require(route.extra_middlewares.is_empty(), ProxyFeature::ExtraMiddlewares)?;
    // An uploaded certificate is served only when the domain names it
    // (PRX-023): Caddy has no store to choose one from by the name asked for.
    // A route over plain HTTP is served none, so it may name none (PRX-030).
    if route.https
        && route.certificate == ProxyCertificate::Custom
        && route.certificate_id.is_none()
    {
        return Err(ProxyError::Unsupported(
            ProxyFeature::CustomCertificate.as_str(),
            ProxyType::Caddy,
        ));
    }
    // The user name must be a bare word: Caddy splits `user password` on
    // whitespace, and a quoted user would be a second argument.
    if routes
        .basic_auth
        .iter()
        .any(|u| u.username.is_empty() || u.username.chars().any(char::is_whitespace))
    {
        return Err(ProxyError::InvalidConfig(
            "a basic-auth user name must be one word".to_owned(),
        ));
    }
    let named_resolver =
        route.custom_cert_resolver.as_deref().is_some_and(|r| !r.is_empty() && r != "letsencrypt");
    require(!named_resolver, ProxyFeature::CustomCertResolver)?;

    let mut out = String::new();
    match &route.path {
        Some(path) if !path.is_empty() => {
            let _ = writeln!(out, "\thandle {} {{", token(&format!("{path}*"))?);
        }
        _ => out.push_str("\thandle {\n"),
    }
    out.push_str("\t\troute {\n");
    if route.strip_path
        && let Some(path) = &route.path
        && !path.is_empty()
    {
        let _ = writeln!(out, "\t\t\turi strip_prefix {}", token(path)?);
    }
    if let Some(internal_path) = &route.internal_path
        && !internal_path.is_empty()
    {
        let path = if internal_path.starts_with('/') {
            internal_path.trim_end_matches('/').to_owned()
        } else {
            format!("/{internal_path}")
        };
        let _ = writeln!(out, "\t\t\trewrite * {}", token(&format!("{path}{{uri}}"))?);
    }
    // The application's prefix, on a route with no internal path of its own.
    if route.internal_path.as_deref().is_none_or(str::is_empty)
        && let Some(prefix) = routes.options.path_prefix()
    {
        let _ = writeln!(out, "\t\t\trewrite * {}", token(&format!("{prefix}{{uri}}"))?);
    }
    if !routes.basic_auth.is_empty() {
        out.push_str("\t\t\tbasic_auth {\n");
        for user in &routes.basic_auth {
            let hash = bcrypt::hash(user.password.as_bytes(), HASH_COST)
                .map_err(|e| ProxyError::InvalidConfig(format!("basic-auth hash: {e}")))?;
            let _ = writeln!(out, "\t\t\t\t{} {}", user.username, token(&hash)?);
        }
        out.push_str("\t\t\t}\n");
    }
    if route.forward_auth {
        let auth = routes.forward_auth.as_ref().ok_or_else(|| {
            ProxyError::Unsupported(ProxyFeature::ForwardAuth.as_str(), ProxyType::Caddy)
        })?;
        out.push_str(&render_forward_auth(auth)?);
    }
    if route.edge_cache {
        let auth = routes
            .edge_forward_auth
            .as_ref()
            .ok_or(ProxyError::Unsupported("edge_cache", ProxyType::Caddy))?;
        out.push_str(&render_edge_cache(auth)?);
    }
    if route.edge_forward_auth {
        let auth = routes
            .edge_forward_auth
            .as_ref()
            .ok_or(ProxyError::Unsupported("edge_forward_auth", ProxyType::Caddy))?;
        // The edge entry (P25.S02/S03) on this very host, proxied to the
        // panel: Caddy cannot show the auth answer's body, so a 401 goes
        // to the entry page, which serves the challenge or sign-in.
        // It is handled before the hook below, so the entry path itself
        // is never challenged.
        out.push_str(&render_edge_entry(auth)?);
        out.push_str(&render_edge_forward_auth(auth)?);
    }
    for (n, redirect) in routes.redirects.iter().enumerate() {
        let matcher = format!("oxploy_redirect_{n}");
        let code = if redirect.permanent { 301 } else { 302 };
        let _ = writeln!(
            out,
            "\t\t\tredir @{matcher} {} {code}",
            token(&caddy_replacement(&redirect.replacement, &matcher))?
        );
    }
    let upstream = route.service.clone().unwrap_or_else(|| routes.upstream.clone());
    // One token for host and port together: quoting the host alone
    // (`host`:4180) makes Caddy read two upstreams, the second with
    // an empty host, so any port other than the upstream's own 80
    // was never dialled (live on `proxy_switch_routes`).
    let _ = writeln!(out, "\t\t\treverse_proxy {}", token(&format!("{upstream}:{}", route.port))?);
    out.push_str("\t\t}\n");
    out.push_str("\t}\n");
    Ok(out)
}

/// The `forward_auth` directive (P09.S04): every request is checked at the
/// path of the auth service, and the user's headers of the `200` answer are
/// copied onto the request. A `401` is not passed on: the user is redirected
/// to the sign-in address of the auth service, which takes the address to
/// return to as `rd`.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a value that cannot be written as a
/// Caddyfile token.
fn render_forward_auth(auth: &ProxyForwardAuth) -> Result<String, ProxyError> {
    // Caddy names the upstream and the path apart: `http://host:port/path`.
    let (upstream, path) =
        auth.address.strip_prefix("http://").and_then(|rest| rest.split_once('/')).ok_or_else(
            || ProxyError::InvalidConfig(format!("'{}' is not an http address", auth.address)),
        )?;
    let headers = auth.response_headers.join(" ");
    let redirect = format!("{}?rd={{scheme}}://{{host}}{{uri}}", auth.sign_in_url);
    let mut out = String::new();
    let _ = writeln!(out, "\t\t\tforward_auth {} {{", token(upstream)?);
    let _ = writeln!(out, "\t\t\t\turi {}", token(&format!("/{path}"))?);
    let _ = writeln!(out, "\t\t\t\tcopy_headers {headers}");
    // The denied-response matcher is defined inside the forward_auth
    // block and its handler is a sibling: wrapping both in an outer
    // handle_response made Caddy reject the whole file ("getting
    // matcher module 'status'"), so no site of the app loaded at all
    // (live on `forward_auth` with Caddy).
    out.push_str("\t\t\t\t@oxploy_unauthorized status 401\n");
    out.push_str("\t\t\t\thandle_response @oxploy_unauthorized {\n");
    let _ = writeln!(out, "\t\t\t\t\tredir * {} 302", token(&redirect)?);
    out.push_str("\t\t\t\t}\n");
    out.push_str("\t\t\t}\n");
    Ok(out)
}

/// The same-host edge entry (P25.S02/S03): `/.oxploy/edge-entry` on the
/// application's host is proxied to the panel's entry endpoint, which
/// serves the proof-of-work page or sends the visitor to sign in. The
/// upstream is the panel address of the edge service.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a value that cannot be written as a
/// Caddyfile token, or an address that is not an http one.
fn render_edge_entry(auth: &ProxyForwardAuth) -> Result<String, ProxyError> {
    let upstream =
        auth.address.strip_prefix("http://").and_then(|rest| rest.split('/').next()).ok_or_else(
            || ProxyError::InvalidConfig(format!("'{}' is not an http address", auth.address)),
        )?;
    let mut out = String::new();
    out.push_str("\t\t\t@oxploy_edge_entry path /.oxploy/*\n");
    out.push_str("\t\t\thandle @oxploy_edge_entry {\n");
    let _ = writeln!(out, "\t\t\t\turi strip_prefix {}", token("/.oxploy")?);
    let _ = writeln!(out, "\t\t\t\treverse_proxy {} {{", token(upstream)?);
    out.push_str("\t\t\t\theader_up Host {host}\n");
    out.push_str("\t		}\n");
    out.push_str("\t		}\n");
    Ok(out)
}

/// The `forward_auth` block of the edge hook (P25.S01): every request is
/// checked at the panel's edge endpoint. A `401` (challenge or gate
/// sign-in) redirects to the entry address — the public panel entry
/// when one is configured, else the same-host entry above — with the
/// original address as `rd`.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] for a value that cannot be written as a
/// Caddyfile token, or an address that is not an http one.
/// The static-asset cache (P25.S04, EDG-009): cacheable GET/HEAD
/// requests for static extensions are routed to the panel cache
/// endpoint, which serves a stored body on a hit and fetches/stores on
/// a miss. The endpoint enforces the edge decision itself.
fn render_edge_cache(auth: &ProxyForwardAuth) -> Result<String, ProxyError> {
    let upstream =
        auth.address.strip_prefix("http://").and_then(|rest| rest.split('/').next()).ok_or_else(
            || ProxyError::InvalidConfig(format!("'{}' is not an http address", auth.address)),
        )?;
    let mut out = String::new();
    out.push_str(
        "			@oxploy_edge_cache {
",
    );
    out.push_str(
        "				method GET HEAD
",
    );
    out.push_str("				path_regexp cacheasset (?i)\\.(css|js|mjs|map|png|jpg|jpeg|gif|svg|webp|avif|ico|woff2?|ttf|otf|eot|pdf|wasm)(\\?.*)?$\n");
    out.push_str(
        "			}
",
    );
    out.push_str(
        "			handle @oxploy_edge_cache {
",
    );
    out.push_str(
        "				rewrite * /api/v1/edge/cache
",
    );
    let _ = writeln!(out, "				reverse_proxy {} {{", token(upstream)?);
    out.push_str(
        "					header_up Host {host}
",
    );
    out.push_str(
        "				}
",
    );
    out.push_str(
        "			}
",
    );
    Ok(out)
}

fn render_edge_forward_auth(auth: &ProxyForwardAuth) -> Result<String, ProxyError> {
    let (upstream, path) =
        auth.address.strip_prefix("http://").and_then(|rest| rest.split_once('/')).ok_or_else(
            || ProxyError::InvalidConfig(format!("'{}' is not an http address", auth.address)),
        )?;
    let headers = auth.response_headers.join(" ");
    let entry = if auth.sign_in_url.trim().is_empty() {
        "/.oxploy/api/v1/edge/entry".to_owned()
    } else {
        auth.sign_in_url.trim_end_matches('/').to_owned()
    };
    let redirect = format!("{entry}?rd={{scheme}}://{{host}}{{uri}}");
    let mut out = String::new();
    let _ = writeln!(out, "\t		forward_auth {} {{", token(upstream)?);
    let _ = writeln!(out, "\t		\turi {}", token(&format!("/{path}"))?);
    let _ = writeln!(out, "\t		\tcopy_headers {headers}");
    out.push_str("\t		\t@oxploy_edge_unauthorized status 401\n");
    out.push_str("\t		\thandle_response @oxploy_edge_unauthorized {\n");
    let _ = writeln!(out, "\t		\t\tredir * {} 302", token(&redirect)?);
    out.push_str("\t		\t}\n");
    out.push_str("\t		}\n");
    Ok(out)
}

/// The named matchers of the redirects of an application, declared once per
/// site block.
fn redirect_matchers(routes: &ProxyAppRoutes, out: &mut String) -> Result<(), ProxyError> {
    for (n, redirect) in routes.redirects.iter().enumerate() {
        let _ = writeln!(out, "\t@oxploy_redirect_{n} path_regexp {}", token(&redirect.regex)?);
    }
    Ok(())
}

/// Say a Traefik replacement in Caddy's placeholders: `$1` and `${name}`
/// become `{re.<matcher>.<group>}`, and `$$` a dollar, as Go's `Expand`
/// reads them for Traefik.
fn caddy_replacement(replacement: &str, matcher: &str) -> String {
    let mut out = String::with_capacity(replacement.len());
    let mut rest = replacement;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(first) = after.chars().next() else {
            out.push('$');
            return out;
        };
        if first == '$' {
            out.push('$');
            rest = &after[1..];
            continue;
        }
        if first == '{' {
            if let Some(j) = after.find('}') {
                let _ = write!(out, "{{re.{matcher}.{}}}", &after[1..j]);
                rest = &after[j + 1..];
            } else {
                out.push('$');
                rest = after;
            }
            continue;
        }
        let name: String =
            after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if name.is_empty() {
            out.push('$');
            rest = after;
            continue;
        }
        let _ = write!(out, "{{re.{matcher}.{name}}}");
        rest = &after[name.len()..];
    }
    out.push_str(rest);
    out
}

/// Drop what could take a file name out of the sites directory.
fn file_stem(app_name: &str) -> String {
    let stem: String = app_name.chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
    if stem.trim_matches('.').is_empty() { "unnamed".to_owned() } else { stem }
}

/// The site file of an application, relative to the data dir.
#[must_use]
pub fn app_route_file(app_name: &str) -> PathBuf {
    PathBuf::from("caddy").join("sites").join(format!("{}.caddy", file_stem(app_name)))
}
#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_proxy::{
        ProxyAppOptions, ProxyAuthUser, ProxyCertificate, ProxyRedirect, ProxyRoute,
    };

    /// A redirect matcher Caddy 2.x registers is `path_regexp`, not
    /// `regexp`: with the latter the whole site file fails to load on
    /// reload and every later route of the application is silently not
    /// applied (live: `domain_basic` on Caddy answered 200 past both the
    /// redirect and basic auth).
    #[test]
    fn a_redirect_is_written_with_the_path_regexp_matcher() {
        let routes = ProxyAppRoutes {
            app_name: "app".to_owned(),
            upstream: "oxploy-app".to_owned(),
            base_port: 80,
            routes: vec![ProxyRoute {
                host: "app.example.com".to_owned(),
                https: false,
                path: None,
                strip_path: false,
                internal_path: None,
                service: None,
                port: 80,
                custom_entrypoint: None,
                certificate: ProxyCertificate::None,
                certificate_id: None,
                custom_cert_resolver: None,
                extra_middlewares: Vec::new(),
                forward_auth: false,
                edge_forward_auth: false,
                edge_cache: false,
                primary: false,
            }],
            disabled_hosts: Vec::new(),
            redirects: vec![ProxyRedirect {
                regex: "^(.*)/old$".to_owned(),
                replacement: "$1/new".to_owned(),
                permanent: true,
                unique_config_key: None,
            }],
            basic_auth: vec![ProxyAuthUser {
                username: "e2e-user".to_owned(),
                password: "e2e-secret-password".to_owned(),
            }],
            options: ProxyAppOptions::default(),
            forward_auth: None,
            edge_forward_auth: None,
            access_log: false,
        };
        let rendered = render_app_routes(&routes);
        assert!(rendered.is_ok(), "routes render: {rendered:?}");
        let rendered = rendered.unwrap_or_default();
        let text = String::from_utf8(rendered[0].content.clone());
        assert!(text.is_ok(), "utf8");
        let text = text.unwrap_or_default();
        assert!(text.contains("path_regexp"), "{text}");
        assert!(!text.contains(" regexp "), "{text}");
        assert!(text.contains("{re.oxploy_redirect_0.1}/new"), "{text}");
        // Host and port are one quoted token: `host`:4180 reads as two
        // upstreams in Caddy, the second with an empty host.
        assert!(text.contains("reverse_proxy `oxploy-app:80`"), "{text}");
    }
}
