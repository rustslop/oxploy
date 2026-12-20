//! Reverse proxy abstraction for Oxploy.
//!
//! Defines a trait that allows swapping between Traefik and Caddy as the
//! platform's reverse proxy. Each implementation manages its own container
//! lifecycle, config file generation, and routing configuration.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod error;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

pub use error::ProxyError;

/// Which reverse proxy backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProxyType {
    /// Traefik reverse proxy (default).
    Traefik,
    /// Caddy reverse proxy.
    Caddy,
    /// Bring your own: Oxploy writes no proxy config and manages no proxy
    /// container on that server (D-08).
    None,
}

impl ProxyType {
    /// Every proxy type, in the order the API lists them.
    pub const ALL: [Self; 3] = [Self::Traefik, Self::Caddy, Self::None];

    /// Parse from a string (case-insensitive).
    ///
    /// # Errors
    ///
    /// Returns an error if the string is not "traefik", "caddy" or "none".
    pub fn from_str_ci(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "traefik" => Ok(Self::Traefik),
            "caddy" => Ok(Self::Caddy),
            "none" => Ok(Self::None),
            other => {
                Err(format!("Unknown proxy type: {other}. Must be 'traefik', 'caddy' or 'none'"))
            }
        }
    }

    /// The feature-support table of this proxy.
    pub const fn capabilities(&self) -> &'static ProxyCapabilities {
        match self {
            Self::Traefik => &ProxyCapabilities::TRAEFIK,
            Self::Caddy => &ProxyCapabilities::CADDY,
            Self::None => &ProxyCapabilities::NONE,
        }
    }
}

impl std::fmt::Display for ProxyType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Traefik => write!(f, "traefik"),
            Self::Caddy => write!(f, "caddy"),
            Self::None => write!(f, "none"),
        }
    }
}

/// One option of a domain, redirect or security row.
///
/// The feature-support table says for each proxy whether it can honour each
/// one (D-08): an option a proxy cannot do is refused with `422`, never
/// written and ignored.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProxyFeature {
    /// Regex redirects (`redirectRegex` in Traefik, `redir` in Caddy).
    Redirects,
    /// Basic-auth users.
    BasicAuth,
    /// A domain that routes one path prefix of its host.
    PathPrefix,
    /// Removing the routed prefix before the request reaches the app.
    StripPath,
    /// Rewriting the request path onto an internal path.
    InternalPath,
    /// A domain served over plain HTTP only.
    PlainHttp,
    /// A `*.example.com` host.
    WildcardHost,
    /// A Let's Encrypt certificate.
    LetsEncrypt,
    /// A certificate uploaded by the user.
    CustomCertificate,
    /// A named ACME resolver other than the built-in `letsencrypt` one.
    CustomCertResolver,
    /// A Traefik entrypoint other than `web` and `websecure`.
    CustomEntrypoint,
    /// Middleware names defined in another dynamic config file.
    ExtraMiddlewares,
    /// The forward-auth hook (P09.S04).
    ForwardAuth,
    /// Answering plain HTTP with a `301` to HTTPS (P09.S03).
    ForceHttps,
    /// Sending one of a host and its `www.` variant to the other (P09.S03).
    WwwRedirect,
    /// Compressing responses (P09.S03).
    Gzip,
    /// Putting a prefix on the path of every request before the app (P09.S03).
    AddPathPrefix,
}

impl ProxyFeature {
    /// Every feature, in the order the API lists them.
    pub const ALL: [Self; 17] = [
        Self::Redirects,
        Self::BasicAuth,
        Self::PathPrefix,
        Self::StripPath,
        Self::InternalPath,
        Self::PlainHttp,
        Self::WildcardHost,
        Self::LetsEncrypt,
        Self::CustomCertificate,
        Self::CustomCertResolver,
        Self::CustomEntrypoint,
        Self::ExtraMiddlewares,
        Self::ForwardAuth,
        Self::ForceHttps,
        Self::WwwRedirect,
        Self::Gzip,
        Self::AddPathPrefix,
    ];

    /// The request field that carries the option, for the `422` it gets.
    pub const fn field(&self) -> &'static str {
        match self {
            Self::Redirects => "regex",
            Self::BasicAuth => "username",
            Self::PathPrefix => "path",
            Self::StripPath => "strip_path",
            Self::InternalPath => "internal_path",
            Self::PlainHttp => "https",
            Self::WildcardHost => "host",
            Self::LetsEncrypt | Self::CustomCertificate => "certificate_type",
            Self::CustomCertResolver => "custom_cert_resolver",
            Self::CustomEntrypoint => "custom_entrypoint",
            Self::ExtraMiddlewares => "middlewares",
            Self::ForwardAuth => "forward_auth_enabled",
            Self::ForceHttps => "force_https",
            Self::WwwRedirect => "www_redirect",
            Self::Gzip => "gzip",
            Self::AddPathPrefix => "add_path_prefix",
        }
    }

    /// Why a proxy that lacks the feature lacks it.
    pub const fn unsupported_reason(&self) -> &'static str {
        match self {
            Self::CustomCertResolver => "Caddy has one ACME configuration and no named resolvers",
            Self::CustomEntrypoint => "Caddy has no Traefik entrypoints",
            Self::ExtraMiddlewares => "Traefik middleware files mean nothing to Caddy",
            Self::ForwardAuth => "the proxy has no forward-auth hook",
            _ => "the proxy has no such option",
        }
    }

    /// The snake_case name the API uses for this feature.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Redirects => "redirects",
            Self::BasicAuth => "basic_auth",
            Self::PathPrefix => "path_prefix",
            Self::StripPath => "strip_path",
            Self::InternalPath => "internal_path",
            Self::PlainHttp => "plain_http",
            Self::WildcardHost => "wildcard_host",
            Self::LetsEncrypt => "lets_encrypt",
            Self::CustomCertificate => "custom_certificate",
            Self::CustomCertResolver => "custom_cert_resolver",
            Self::CustomEntrypoint => "custom_entrypoint",
            Self::ExtraMiddlewares => "extra_middlewares",
            Self::ForwardAuth => "forward_auth",
            Self::ForceHttps => "force_https",
            Self::WwwRedirect => "www_redirect",
            Self::Gzip => "gzip",
            Self::AddPathPrefix => "add_path_prefix",
        }
    }
}

/// The feature-support table of one proxy: which options it can honour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
#[allow(clippy::struct_excessive_bools)]
pub struct ProxyCapabilities {
    /// Regex redirects.
    pub redirects: bool,
    /// Basic-auth users.
    pub basic_auth: bool,
    /// A domain that routes one path prefix of its host.
    pub path_prefix: bool,
    /// Removing the routed prefix before the request reaches the app.
    pub strip_path: bool,
    /// Rewriting the request path onto an internal path.
    pub internal_path: bool,
    /// A domain served over plain HTTP only.
    pub plain_http: bool,
    /// A `*.example.com` host.
    pub wildcard_host: bool,
    /// A Let's Encrypt certificate.
    pub lets_encrypt: bool,
    /// A certificate uploaded by the user.
    pub custom_certificate: bool,
    /// A named ACME resolver other than the built-in `letsencrypt` one.
    pub custom_cert_resolver: bool,
    /// A Traefik entrypoint other than `web` and `websecure`.
    pub custom_entrypoint: bool,
    /// Middleware names defined in another dynamic config file.
    pub extra_middlewares: bool,
    /// The forward-auth hook (P09.S04).
    pub forward_auth: bool,
    /// Answering plain HTTP with a `301` to HTTPS (P09.S03).
    pub force_https: bool,
    /// Sending one of a host and its `www.` variant to the other (P09.S03).
    pub www_redirect: bool,
    /// Compressing responses (P09.S03).
    pub gzip: bool,
    /// Putting a prefix on the path of every request before the app (P09.S03).
    pub add_path_prefix: bool,
}

impl ProxyCapabilities {
    /// No option: the `none` proxy honours nothing, because Oxploy writes
    /// nothing for it.
    pub const NONE: Self = Self {
        redirects: false,
        basic_auth: false,
        path_prefix: false,
        strip_path: false,
        internal_path: false,
        plain_http: false,
        wildcard_host: false,
        lets_encrypt: false,
        custom_certificate: false,
        custom_cert_resolver: false,
        custom_entrypoint: false,
        extra_middlewares: false,
        forward_auth: false,
        force_https: false,
        www_redirect: false,
        gzip: false,
        add_path_prefix: false,
    };

    /// Traefik: every option.
    pub const TRAEFIK: Self = Self {
        redirects: true,
        basic_auth: true,
        path_prefix: true,
        strip_path: true,
        internal_path: true,
        plain_http: true,
        wildcard_host: true,
        lets_encrypt: true,
        custom_certificate: true,
        custom_cert_resolver: true,
        custom_entrypoint: true,
        extra_middlewares: true,
        forward_auth: true,
        force_https: true,
        www_redirect: true,
        gzip: true,
        add_path_prefix: true,
    };

    /// Caddy. It has no Traefik entrypoints, no Traefik middleware files and
    /// no named ACME resolvers. Forward auth is its `forward_auth` directive
    /// (P09.S04), and the application's own options (P09.S03) are a `redir`
    /// site for force HTTPS, a `redir` for the other `www.` variant,
    /// `encode gzip` and a `rewrite` of the added prefix.
    /// An uploaded certificate is served only when the domain names it: a
    /// site block names its own files (PRX-023), where Traefik picks the
    /// certificate of each request by the name it asks for.
    pub const CADDY: Self = Self {
        redirects: true,
        basic_auth: true,
        path_prefix: true,
        strip_path: true,
        internal_path: true,
        plain_http: true,
        wildcard_host: true,
        lets_encrypt: true,
        custom_certificate: true,
        custom_cert_resolver: false,
        custom_entrypoint: false,
        extra_middlewares: false,
        forward_auth: true,
        force_https: true,
        www_redirect: true,
        gzip: true,
        add_path_prefix: true,
    };

    /// Whether the proxy can honour `feature`.
    pub const fn supports(&self, feature: ProxyFeature) -> bool {
        match feature {
            ProxyFeature::Redirects => self.redirects,
            ProxyFeature::BasicAuth => self.basic_auth,
            ProxyFeature::PathPrefix => self.path_prefix,
            ProxyFeature::StripPath => self.strip_path,
            ProxyFeature::InternalPath => self.internal_path,
            ProxyFeature::PlainHttp => self.plain_http,
            ProxyFeature::WildcardHost => self.wildcard_host,
            ProxyFeature::LetsEncrypt => self.lets_encrypt,
            ProxyFeature::CustomCertificate => self.custom_certificate,
            ProxyFeature::CustomCertResolver => self.custom_cert_resolver,
            ProxyFeature::CustomEntrypoint => self.custom_entrypoint,
            ProxyFeature::ExtraMiddlewares => self.extra_middlewares,
            ProxyFeature::ForwardAuth => self.forward_auth,
            ProxyFeature::ForceHttps => self.force_https,
            ProxyFeature::WwwRedirect => self.www_redirect,
            ProxyFeature::Gzip => self.gzip,
            ProxyFeature::AddPathPrefix => self.add_path_prefix,
        }
    }

    /// Every feature the proxy cannot honour, in the order of
    /// [`ProxyFeature::ALL`].
    pub fn unsupported(&self) -> Vec<ProxyFeature> {
        ProxyFeature::ALL.into_iter().filter(|f| !self.supports(*f)).collect()
    }
}

/// Specification for a reverse proxy container.
///
/// This is a pure data struct — the caller uses `DockerClient` to act on it.
/// No Docker dependency in this crate.
#[derive(Debug, Clone)]
pub struct ProxyContainerSpec {
    /// Container name (e.g., "oxploy-traefik").
    pub name: String,
    /// Container image (e.g., "traefik:v3").
    pub image: String,
    /// Environment variables.
    pub env: HashMap<String, String>,
    /// Docker labels.
    pub labels: HashMap<String, String>,
    /// Bind mounts (host:container[:flags]).
    pub binds: Vec<String>,
    /// Port bindings as (host_port, container_port, protocol).
    pub port_bindings: Vec<(u16, u16, String)>,
    /// Network to attach to.
    pub network: Option<String>,
    /// Restart policy (e.g., "always").
    pub restart_policy: Option<String>,
    /// Command arguments.
    pub cmd: Vec<String>,
}

/// Input for generating Docker routing labels.
#[derive(Debug, Clone)]
pub struct ProxyLabelInput {
    /// Application / service identifier.
    pub app_name: String,
    /// External hostname.
    pub domain: String,
    /// Internal container port.
    pub port: u16,
    /// Whether to enable HTTPS.
    pub https: bool,
}

/// Application routing configuration (proxy-agnostic).
///
/// Each proxy implementation translates this into its native format
/// (YAML dynamic config for Traefik, Caddyfile snippet for Caddy).
#[derive(Debug, Clone)]
pub struct ProxyAppConfig {
    /// External domains for this app.
    pub domains: Vec<String>,
    /// Internal container port.
    pub port: u16,
    /// Whether to enable HTTPS.
    pub https: bool,
}

/// The certificate a route is served with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyCertificate {
    /// One from Let's Encrypt (or the ACME server the proxy is set up with).
    LetsEncrypt,
    /// One the user uploaded.
    Custom,
    /// None named: the proxy serves what it has.
    None,
}

/// Where the files of an uploaded certificate are on its server.
///
/// They are under the data dir (PRX-023). Traefik loads every certificate
/// there and serves the one whose names match the host a request asks for; a
/// Caddy site block names the two files of the one its domain uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyCertificateFiles {
    /// The PEM chain.
    pub certificate: PathBuf,
    /// The PEM private key.
    pub key: PathBuf,
}

/// The files of the uploaded certificate `certificate_id`, under the data dir
/// of its server (PRX-023).
#[must_use]
pub fn certificate_files(certificate_id: &str) -> ProxyCertificateFiles {
    let dir = Path::new("traefik").join("certificates").join(certificate_id);
    ProxyCertificateFiles {
        certificate: dir.join(CERTIFICATE_CHAIN_FILE),
        key: dir.join(CERTIFICATE_KEY_FILE),
    }
}

/// The name of the chain file of an uploaded certificate.
pub const CERTIFICATE_CHAIN_FILE: &str = "chain.crt";

/// The name of the private key file of an uploaded certificate.
pub const CERTIFICATE_KEY_FILE: &str = "privkey.key";

/// One domain row, as every proxy renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyRoute {
    /// External hostname, `*.example.com` for a wildcard.
    pub host: String,
    /// Whether the route is served over HTTPS.
    pub https: bool,
    /// Path prefix the route answers, when it answers one.
    pub path: Option<String>,
    /// Remove `path` before the request reaches the app.
    pub strip_path: bool,
    /// Path the request is rewritten onto before it reaches the app.
    pub internal_path: Option<String>,
    /// The service the route targets, when it is not the application's own.
    pub service: Option<String>,
    /// The port the route targets on that service.
    pub port: u16,
    /// A proxy-specific entrypoint the route listens on.
    pub custom_entrypoint: Option<String>,
    /// The certificate the route is served with.
    pub certificate: ProxyCertificate,
    /// The uploaded certificate the domain names, by the id of its row, when
    /// `certificate` is [`ProxyCertificate::Custom`] and it names one
    /// (PRX-023).
    pub certificate_id: Option<String>,
    /// Name of the ACME resolver, when `certificate` is [`ProxyCertificate::Custom`].
    pub custom_cert_resolver: Option<String>,
    /// Middleware names defined in another config file.
    pub extra_middlewares: Vec<String>,
    /// Whether the forward-auth hook applies.
    pub forward_auth: bool,
    /// Whether the edge hook applies (P25): the proxy asks the panel's
    /// edge endpoint (rules, signatures, attack mode, access gate)
    /// about every request to this route.
    pub edge_forward_auth: bool,
    /// Serve static assets through the panel cache (P25.S04, EDG-009)
    /// so a cached hit is answered without reaching the origin.
    pub edge_cache: bool,
    /// Whether the domain is the primary one of its application, to which
    /// every other domain of it sends its requests (DOM-018).
    pub primary: bool,
}

impl ProxyRoute {
    /// The uploaded certificate the domain names, when it is served with one
    /// (PRX-023): [`Self::certificate_id`] of a route whose certificate is
    /// [`ProxyCertificate::Custom`]. Another route names none, whatever its
    /// row holds.
    #[must_use]
    pub fn uploaded_certificate(&self) -> Option<&str> {
        (self.certificate == ProxyCertificate::Custom)
            .then_some(self.certificate_id.as_deref())
            .flatten()
    }
}

/// One redirect rule, as every proxy renders it: `regex` is matched against
/// the request path, and `replacement` refers to its capture groups as
/// `$1`, `${name}` and `$$` (a literal dollar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyRedirect {
    /// Go regular expression the request path is matched against.
    pub regex: String,
    /// Where the request goes instead.
    pub replacement: String,
    /// `301` instead of `302`.
    pub permanent: bool,
    /// Number that tells two redirects of one application apart in their
    /// config names, when the row has one.
    pub unique_config_key: Option<i32>,
}

/// One basic-auth user, with the password as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyAuthUser {
    /// Login name.
    pub username: String,
    /// Password, unhashed.
    pub password: String,
}

/// The auth service a server runs for forward auth (P09.S04): one container
/// the proxy of that server asks about every request to a protected domain.
///
/// It answers a signed-in request with `200` and the user's
/// [`response_headers`](Self::response_headers), which are set on the request
/// that reaches the app, and an unauthenticated one with a `401`, which the
/// proxies turn into a redirect to [`sign_in_url`](Self::sign_in_url).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyForwardAuth {
    /// Where a request is checked, as the proxy on the server reaches it.
    pub address: String,
    /// Where an unauthenticated request is sent to sign in. Its query takes
    /// `rd`, the address the user is sent back to.
    pub sign_in_url: String,
    /// Headers of the auth answer that are set on the request to the app.
    pub response_headers: Vec<String>,
}

/// Name of the container the auth service runs in, which keys its config
/// files (P09.S04).
pub const FORWARD_AUTH_CONTAINER: &str = "oxploy-forward-auth";

/// The port the auth service listens on.
pub const FORWARD_AUTH_PORT: u16 = 4180;

/// The name the proxy reaches the panel's own container by on the shared
/// network, which `oxploy setup` attaches it to with this alias (DOM-015).
pub const PANEL_UPSTREAM: &str = "oxploy-panel";

/// The port the panel listens on inside its container.
pub const PANEL_PORT: u16 = 3000;

/// The path the panel answers the ask endpoint of on-demand TLS on (DOM-016).
pub const ON_DEMAND_ASK_PATH: &str = "/api/v1/tls/ask";

/// The path the panel answers the edge forward-auth hook on (P25.S01).
pub const EDGE_FORWARD_AUTH_PATH: &str = "/api/v1/edge/forward-auth";

/// The path of the panel's edge entry page (challenge and gate sign-in
/// landing) on its public URL (P25.S02/S03).
pub const EDGE_ENTRY_PATH: &str = "/api/v1/edge/entry";

/// Where a proxy with on-demand TLS asks whether it may get a certificate for
/// a host: the panel, as the proxy reaches it on the shared network.
#[must_use]
pub fn on_demand_ask_url() -> String {
    format!("http://{PANEL_UPSTREAM}:{PANEL_PORT}{ON_DEMAND_ASK_PATH}")
}

/// The image the auth service is made from.
///
/// `OXPLOY_FORWARD_AUTH_IMAGE` names another one. It is oauth2-proxy, which
/// answers `/oauth2/auth` for a proxy's forward-auth hook and signs users in
/// through an OpenID Connect provider.
pub const FORWARD_AUTH_IMAGE: &str = "quay.io/oauth2-proxy/oauth2-proxy:v7.15.6";

impl ProxyForwardAuth {
    /// The container Oxploy deploys on a server (P09.S04).
    ///
    /// It is reached by its name on the network the proxy is attached to. The
    /// URL the user signs in at is left empty: it is the auth domain of the
    /// server, which only the server's settings know.
    #[must_use]
    pub fn deployed() -> Self {
        Self {
            address: format!("http://{FORWARD_AUTH_CONTAINER}:{FORWARD_AUTH_PORT}/oauth2/auth"),
            sign_in_url: String::new(),
            response_headers: [
                "X-Auth-Request-User",
                "X-Auth-Request-Email",
                "X-Auth-Request-Groups",
                "X-Auth-Request-Preferred-Username",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }

    /// The panel's edge endpoint (P25.S01, O-8): the proxy asks it about
    /// every request to a route whose project has edge rules, attack
    /// mode, signatures or an access gate. It is reached as the proxy
    /// reaches the panel on the shared network, like the TLS ask
    /// endpoint. `OXPLOY_EDGE_FORWARD_AUTH_URL` overrides the address
    /// for a panel the proxy cannot reach under that name (a panel
    /// process beside a Docker-in-Docker host, as in the test stack).
    /// The sign-in/entry URL is public: the jobs layer fills it from
    /// `OXPLOY_PUBLIC_URL` when one is configured, and leaves it empty
    /// (Traefik answers carry the entry address themselves) otherwise.
    #[must_use]
    pub fn edge_panel() -> Self {
        let address = std::env::var("OXPLOY_EDGE_FORWARD_AUTH_URL")
            .ok()
            .map(|value| value.trim().trim_end_matches('/').to_owned())
            .filter(|value| value.starts_with("http://") || value.starts_with("https://"))
            .unwrap_or_else(|| {
                format!("http://{PANEL_UPSTREAM}:{PANEL_PORT}{EDGE_FORWARD_AUTH_PATH}")
            });
        Self {
            address,
            sign_in_url: String::new(),
            response_headers: [
                "X-Oxploy-Edge-Decision",
                "X-Oxploy-Rewrite-Path",
                "X-Oxploy-Rewrite-Headers",
                "X-Oxploy-Cache-Version",
                "X-Oxploy-Cache-Control",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }

    /// The image the auth service is made from.
    #[must_use]
    pub fn image() -> String {
        std::env::var("OXPLOY_FORWARD_AUTH_IMAGE")
            .ok()
            .filter(|image| !image.trim().is_empty())
            .unwrap_or_else(|| FORWARD_AUTH_IMAGE.to_owned())
    }
}

/// Where the `www.` variant of an application's hosts goes (P09.S03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyWwwRedirect {
    /// Both the bare host and its `www.` variant are served.
    #[default]
    None,
    /// A bare host is redirected to `www.` before it.
    Www,
    /// A `www.` host is redirected to the bare host.
    NonWww,
}

/// The routing options of an application, as every proxy renders them
/// (P09.S03).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProxyAppOptions {
    /// Answer a request over plain HTTP to a host served over HTTPS with a
    /// `301` to the same address over HTTPS.
    pub force_https: bool,
    /// Where the `www.` variant of each host goes. A `*.example.com` host is
    /// never redirected, since it has no single variant to go to.
    pub www_redirect: ProxyWwwRedirect,
    /// Compress the responses.
    pub gzip: bool,
    /// A prefix put on the path of every request before it reaches the
    /// application. A route with an internal path of its own keeps that one.
    pub add_path_prefix: Option<String>,
}

impl ProxyAppOptions {
    /// The host a request to `host` is sent to by the `www.` option, when it
    /// is sent away: the bare host goes to `www.` before it, or `www.` goes.
    #[must_use]
    pub fn www_target(&self, host: &str) -> Option<String> {
        match self.www_redirect {
            ProxyWwwRedirect::None => None,
            ProxyWwwRedirect::Www => (!host.starts_with("www.") && !host.starts_with("*."))
                .then(|| format!("www.{host}")),
            ProxyWwwRedirect::NonWww => host.strip_prefix("www.").map(str::to_owned),
        }
    }

    /// The prefix to add to a request path, as the proxies write it: starting
    /// with a slash and without the trailing one. `None` for no prefix or for
    /// `/`, which adds nothing.
    #[must_use]
    pub fn path_prefix(&self) -> Option<&str> {
        let prefix = self.add_path_prefix.as_deref()?.trim().trim_end_matches('/');
        (!prefix.is_empty()).then_some(prefix)
    }
}

/// A domain whose row is disabled (P09.S05): the proxy answers `404` on its
/// addresses instead of routing to the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyDisabledHost {
    /// External hostname.
    pub host: String,
    /// Whether the domain is served over HTTPS.
    pub https: bool,
    /// The uploaded certificate the domain names, by the id of its row, when
    /// it names one (PRX-023): its `404` site is served with it.
    pub certificate_id: Option<String>,
}

/// Every route of one application, as every proxy renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyAppRoutes {
    /// Name of the application, which keys its config files.
    pub app_name: String,
    /// The Swarm service the application runs as.
    pub upstream: String,
    /// Port of `upstream` a route without its own port targets.
    pub base_port: u16,
    /// Domain rows, only those that are enabled.
    pub routes: Vec<ProxyRoute>,
    /// The disabled domain rows, which get no route (P09.S05). A proxy that
    /// does not answer `404` on an address it has no site for, like Caddy,
    /// writes one for each of these.
    pub disabled_hosts: Vec<ProxyDisabledHost>,
    /// Redirect rules, attached to every route.
    pub redirects: Vec<ProxyRedirect>,
    /// Basic-auth users. Empty means no basic auth.
    pub basic_auth: Vec<ProxyAuthUser>,
    /// The routing options of the application itself (P09.S03).
    pub options: ProxyAppOptions,
    /// The auth service of the server a protected route asks, when the server
    /// runs one (P09.S04). A route with forward auth and no service is
    /// refused when the routes are rendered.
    pub forward_auth: Option<ProxyForwardAuth>,
    /// The panel edge endpoint a route with the edge hook asks (P25),
    /// when the application's project has edge configuration. A route
    /// with the edge hook and no service is refused when the routes are
    /// rendered.
    pub edge_forward_auth: Option<ProxyForwardAuth>,
    /// Whether the server counts the access log of its proxy (OBS-025). Traefik
    /// writes one log for all it serves from its static configuration, so it
    /// does not read this; Caddy logs site by site, so it writes a `log`
    /// directive in each site.
    pub access_log: bool,
}

impl ProxyAppRoutes {
    /// The primary route (DOM-018): the domain marked primary. At most one
    /// domain of an application is, as the API makes one primary by clearing
    /// the others.
    #[must_use]
    pub fn primary(&self) -> Option<&ProxyRoute> {
        self.routes.iter().find(|r| r.primary)
    }

    /// Where a request to `route` goes when another domain of the application
    /// is primary: the primary's own host, over the primary's own scheme, as
    /// a bare address the proxies append the path and the query to. `None`
    /// when the route is the primary or shares its host, or when no domain is
    /// primary.
    #[must_use]
    pub fn primary_redirect(&self, route: &ProxyRoute) -> Option<String> {
        let primary = self.primary()?;
        (primary.host != route.host).then(|| {
            let scheme = if primary.https { "https" } else { "http" };
            format!("{scheme}://{}", primary.host)
        })
    }
}

/// One rendered config file, its path relative to the data dir of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfigFile {
    /// Path under the data dir, such as `traefik/dynamic/myapp.yml`.
    pub path: std::path::PathBuf,
    /// Whole content of the file.
    pub content: Vec<u8>,
}

/// What becomes of a file of the first config that is there already: the
/// bytes it is replaced with, or `None` to leave it as it is.
pub type ReplaceExisting = fn(&[u8]) -> Option<Vec<u8>>;

/// One file of the first config of a proxy (PRX-025): what a server needs
/// before the proxy's container first starts.
#[derive(Debug, Clone)]
pub struct ProxyInitialFile {
    /// Path under the data dir, such as `caddy/Caddyfile`.
    pub path: std::path::PathBuf,
    /// What the file holds where none is yet.
    pub content: Vec<u8>,
    /// POSIX mode the file is given where it is written, when one is asked.
    pub mode: Option<u32>,
    /// [`ReplaceExisting`] of a file that is there already. `None` on the
    /// file leaves one that exists alone.
    pub replace_existing: Option<ReplaceExisting>,
}

/// The first config of a proxy (PRX-025): the directories it reads and the
/// files it needs, under the data dir of the server.
#[derive(Debug, Clone, Default)]
pub struct ProxyInitialConfig {
    /// Directories to create, such as `caddy/sites`.
    pub directories: Vec<std::path::PathBuf>,
    /// Files to write.
    pub files: Vec<ProxyInitialFile>,
}

/// Trait that all reverse proxy implementations must satisfy.
///
/// No Docker dependency — `container_spec()` returns a data struct that
/// the caller passes to `DockerClient`. This avoids circular crate deps.
pub trait ReverseProxy: Send + Sync {
    /// Return the proxy type identifier.
    fn proxy_type(&self) -> ProxyType;

    /// The canonical container name for this proxy.
    fn container_name(&self) -> &str;

    /// Generate Docker labels for routing to a service.
    fn generate_labels(&self, input: &ProxyLabelInput) -> HashMap<String, String>;

    /// Write the initial static configuration files.
    ///
    /// Called during `oxploy setup` and on first boot.
    fn write_initial_config(&self, base_path: &Path) -> Result<(), ProxyError>;

    /// The first config of the proxy as
    /// [`write_initial_config`](Self::write_initial_config) leaves a server
    /// that had none, as directories and files under the data dir. A caller
    /// that is not on that server writes them through its `ServerContext`
    /// (PRX-025); `none` has none.
    fn initial_config(&self) -> ProxyInitialConfig;

    /// Build the container specification for this proxy.
    ///
    /// The caller uses `DockerClient` to create and start the container.
    fn container_spec(&self, base_path: &Path, network_name: &str) -> ProxyContainerSpec;

    /// Write a routing config for a specific application.
    fn write_app_config(
        &self,
        base_path: &Path,
        app_name: &str,
        config: &ProxyAppConfig,
    ) -> Result<(), ProxyError>;

    /// Remove the routing config for a specific application.
    fn remove_app_config(&self, base_path: &Path, app_name: &str) -> Result<(), ProxyError>;

    /// The feature-support table of this proxy.
    fn capabilities(&self) -> &'static ProxyCapabilities {
        self.proxy_type().capabilities()
    }

    /// Render every route of an application into the files the proxy reads,
    /// without writing them: the caller writes each one through the
    /// `ServerContext` of the application's server (D-05). A proxy that
    /// honours an option in `routes` that its table does not list returns
    /// [`ProxyError::Unsupported`]; `none` renders no files.
    fn render_app_routes(
        &self,
        routes: &ProxyAppRoutes,
    ) -> Result<Vec<ProxyConfigFile>, ProxyError>;

    /// The files [`Self::render_app_routes`] writes for `app_name`, relative
    /// to the data dir, so the caller can remove them.
    fn app_route_files(&self, app_name: &str) -> Vec<std::path::PathBuf>;

    /// The command that makes the running proxy read its files again, run on
    /// the server after a write. `None` when the proxy watches its files, or
    /// when Oxploy manages no proxy container there.
    fn reload_command(&self) -> Option<String> {
        None
    }

    /// The command, run with `sh -c` inside the proxy container, that ends
    /// with `0` while the proxy answers. The watchdog probes it (PRX-019).
    /// `None` when Oxploy manages no proxy container there.
    fn probe_command(&self) -> Option<String> {
        None
    }
}

/// What the UI shows for a server whose proxy is `none`.
pub const NONE_PROXY_WARNING: &str = "This server runs its own reverse proxy. Oxploy writes no routing config here: domains, redirects and basic auth are stored, and it is up to you to point your proxy at each application.";

/// The `none` proxy: bring your own (D-08). It renders no file, names no
/// file to remove and reloads nothing, so nothing is written on its server.
///
/// [`ReverseProxy::container_spec`] is never asked of it: a caller that
/// manages a container checks [`ReverseProxy::proxy_type`] for
/// [`ProxyType::None`] first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoProxy;

impl NoProxy {
    /// The container name `none` reports, which no container ever has.
    pub const UNUSED_CONTAINER_NAME: &'static str = "oxploy-no-proxy";
}

impl ReverseProxy for NoProxy {
    fn proxy_type(&self) -> ProxyType {
        ProxyType::None
    }

    fn container_name(&self) -> &str {
        Self::UNUSED_CONTAINER_NAME
    }

    fn generate_labels(&self, _input: &ProxyLabelInput) -> HashMap<String, String> {
        HashMap::new()
    }

    fn write_initial_config(&self, _base_path: &Path) -> Result<(), ProxyError> {
        Ok(())
    }

    fn initial_config(&self) -> ProxyInitialConfig {
        ProxyInitialConfig::default()
    }

    fn container_spec(&self, _base_path: &Path, _network_name: &str) -> ProxyContainerSpec {
        ProxyContainerSpec {
            name: Self::UNUSED_CONTAINER_NAME.to_owned(),
            image: String::new(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        }
    }

    fn write_app_config(
        &self,
        _base_path: &Path,
        _app_name: &str,
        _config: &ProxyAppConfig,
    ) -> Result<(), ProxyError> {
        Ok(())
    }

    fn remove_app_config(&self, _base_path: &Path, _app_name: &str) -> Result<(), ProxyError> {
        Ok(())
    }

    fn render_app_routes(
        &self,
        _routes: &ProxyAppRoutes,
    ) -> Result<Vec<ProxyConfigFile>, ProxyError> {
        Ok(Vec::new())
    }

    fn app_route_files(&self, _app_name: &str) -> Vec<std::path::PathBuf> {
        Vec::new()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // ── ProxyType construction ────────────────────────────────────────────

    #[test]
    fn proxy_type_equality() {
        assert_eq!(ProxyType::Traefik, ProxyType::Traefik);
        assert_eq!(ProxyType::Caddy, ProxyType::Caddy);
        assert_ne!(ProxyType::Traefik, ProxyType::Caddy);
    }

    #[test]
    fn proxy_type_copy() {
        let a = ProxyType::Caddy;
        let b = a;
        assert_eq!(a, b);
    }

    #[test]
    fn proxy_type_clone() {
        let a = ProxyType::Traefik;
        let b = a;
        assert_eq!(a, b);
    }

    // ── ProxyType::from_str_ci ────────────────────────────────────────────

    #[test]
    fn from_str_ci_traefik() {
        assert_eq!(ProxyType::from_str_ci("traefik").unwrap(), ProxyType::Traefik);
    }

    #[test]
    fn from_str_ci_caddy() {
        assert_eq!(ProxyType::from_str_ci("caddy").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_uppercase() {
        assert_eq!(ProxyType::from_str_ci("TRAEFIK").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("CADDY").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_mixed_case() {
        assert_eq!(ProxyType::from_str_ci("TrAeFiK").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("CaDdY").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_trims_whitespace() {
        assert_eq!(ProxyType::from_str_ci("  traefik  ").unwrap(), ProxyType::Traefik);
        assert_eq!(ProxyType::from_str_ci("\tcaddy\n").unwrap(), ProxyType::Caddy);
    }

    #[test]
    fn from_str_ci_empty_string() {
        let err = ProxyType::from_str_ci("").unwrap_err();
        assert!(err.contains("Unknown proxy type"), "got: {err}");
    }

    #[test]
    fn from_str_ci_whitespace_only() {
        let err = ProxyType::from_str_ci("   ").unwrap_err();
        assert!(err.contains("Unknown proxy type"), "got: {err}");
    }

    #[test]
    fn from_str_ci_unknown_value() {
        let err = ProxyType::from_str_ci("nginx").unwrap_err();
        assert!(err.contains("nginx"), "got: {err}");
        assert!(err.contains("traefik"), "got: {err}");
        assert!(err.contains("caddy"), "got: {err}");
    }

    // ── ProxyType Display ─────────────────────────────────────────────────

    #[test]
    fn display_traefik() {
        assert_eq!(format!("{}", ProxyType::Traefik), "traefik");
    }

    #[test]
    fn display_caddy() {
        assert_eq!(format!("{}", ProxyType::Caddy), "caddy");
    }

    // ── ProxyType serde serialize ─────────────────────────────────────────

    #[test]
    fn serialize_traefik() {
        let json = serde_json::to_string(&ProxyType::Traefik).unwrap();
        assert_eq!(json, "\"traefik\"");
    }

    #[test]
    fn serialize_caddy() {
        let json = serde_json::to_string(&ProxyType::Caddy).unwrap();
        assert_eq!(json, "\"caddy\"");
    }

    // ── ProxyType serde deserialize ───────────────────────────────────────

    #[test]
    fn deserialize_traefik() {
        let pt: ProxyType = serde_json::from_str("\"traefik\"").unwrap();
        assert_eq!(pt, ProxyType::Traefik);
    }

    #[test]
    fn deserialize_caddy() {
        let pt: ProxyType = serde_json::from_str("\"caddy\"").unwrap();
        assert_eq!(pt, ProxyType::Caddy);
    }

    #[test]
    fn deserialize_uppercase_fails() {
        let res = serde_json::from_str::<ProxyType>("\"TRAEFIK\"");
        assert!(res.is_err(), "expected uppercase to fail in serde");
    }

    #[test]
    fn deserialize_unknown_fails() {
        let res = serde_json::from_str::<ProxyType>("\"nginx\"");
        assert!(res.is_err());
    }

    #[test]
    fn deserialize_empty_string_fails() {
        let res = serde_json::from_str::<ProxyType>("\"\"");
        assert!(res.is_err());
    }

    #[test]
    fn roundtrip_serde() {
        for pt in [ProxyType::Traefik, ProxyType::Caddy] {
            let json = serde_json::to_string(&pt).unwrap();
            let back: ProxyType = serde_json::from_str(&json).unwrap();
            assert_eq!(pt, back);
        }
    }

    // ── ProxyType Debug ───────────────────────────────────────────────────

    #[test]
    fn debug_proxy_type() {
        assert!(format!("{:?}", ProxyType::Traefik).contains("Traefik"));
        assert!(format!("{:?}", ProxyType::Caddy).contains("Caddy"));
    }

    // ── ProxyContainerSpec ────────────────────────────────────────────────

    #[test]
    fn container_spec_construction() {
        let mut env = HashMap::new();
        env.insert("KEY".into(), "value".into());
        let mut labels = HashMap::new();
        labels.insert("traefik.enable".into(), "true".into());
        let spec = ProxyContainerSpec {
            name: "oxploy-traefik".into(),
            image: "traefik:v3".into(),
            env: env.clone(),
            labels: labels.clone(),
            binds: vec!["/var/run/docker.sock:/var/run/docker.sock:ro".into()],
            port_bindings: vec![(80, 80, "tcp".into()), (443, 443, "tcp".into())],
            network: Some("oxploy-network".into()),
            restart_policy: Some("always".into()),
            cmd: vec![],
        };
        assert_eq!(spec.name, "oxploy-traefik");
        assert_eq!(spec.image, "traefik:v3");
        assert_eq!(spec.env.get("KEY").unwrap(), "value");
        assert_eq!(spec.labels.get("traefik.enable").unwrap(), "true");
        assert_eq!(spec.binds.len(), 1);
        assert_eq!(spec.port_bindings.len(), 2);
        assert_eq!(spec.port_bindings[0], (80, 80, "tcp".into()));
        assert_eq!(spec.network.as_deref(), Some("oxploy-network"));
        assert_eq!(spec.restart_policy.as_deref(), Some("always"));
        assert_eq!(spec.cmd, [] as [std::string::String; 0]);
    }

    #[test]
    fn container_spec_clone() {
        let spec = ProxyContainerSpec {
            name: "test".into(),
            image: "img:latest".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        let cloned = spec.clone();
        assert_eq!(cloned.name, spec.name);
    }

    #[test]
    fn container_spec_debug() {
        let spec = ProxyContainerSpec {
            name: "my-proxy".into(),
            image: "img:1".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        let dbg = format!("{spec:?}");
        assert!(dbg.contains("my-proxy"));
    }

    #[test]
    fn container_spec_empty_fields() {
        let spec = ProxyContainerSpec {
            name: String::new(),
            image: String::new(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        assert_eq!(spec.name, "");
        assert_eq!(spec.image, "");
        assert!(spec.env.is_empty());
        assert!(spec.labels.is_empty());
        assert_eq!(spec.binds, [] as [std::string::String; 0]);
        assert_eq!(spec.port_bindings, [] as [(u16, u16, std::string::String); 0]);
        assert!(spec.network.is_none());
        assert!(spec.restart_policy.is_none());
        assert_eq!(spec.cmd, [] as [std::string::String; 0]);
    }

    #[test]
    fn container_spec_port_boundary_values() {
        let spec = ProxyContainerSpec {
            name: "t".into(),
            image: "i".into(),
            env: HashMap::new(),
            labels: HashMap::new(),
            binds: vec![],
            port_bindings: vec![(0, 0, String::new()), (65535, 65535, "udp".into())],
            network: None,
            restart_policy: None,
            cmd: vec![],
        };
        assert_eq!(spec.port_bindings[0].0, 0);
        assert_eq!(spec.port_bindings[1].1, 65535);
    }

    // ── ProxyLabelInput ───────────────────────────────────────────────────

    #[test]
    fn label_input_construction() {
        let input = ProxyLabelInput {
            app_name: "myapp".into(),
            domain: "example.com".into(),
            port: 3000,
            https: true,
        };
        assert_eq!(input.app_name, "myapp");
        assert_eq!(input.domain, "example.com");
        assert_eq!(input.port, 3000);
        assert!(input.https);
    }

    #[test]
    fn label_input_https_false() {
        let input =
            ProxyLabelInput { app_name: "a".into(), domain: "d".into(), port: 8080, https: false };
        assert!(!input.https);
    }

    #[test]
    fn label_input_clone() {
        let input =
            ProxyLabelInput { app_name: "a".into(), domain: "d".into(), port: 80, https: true };
        let cloned = input.clone();
        assert_eq!(cloned.port, input.port);
    }

    #[test]
    fn label_input_debug() {
        let input = ProxyLabelInput {
            app_name: "testapp".into(),
            domain: "test.dev".into(),
            port: 443,
            https: true,
        };
        let dbg = format!("{input:?}");
        assert!(dbg.contains("testapp"));
        assert!(dbg.contains("test.dev"));
    }

    #[test]
    fn label_input_empty_strings() {
        let input = ProxyLabelInput {
            app_name: String::new(),
            domain: String::new(),
            port: 0,
            https: false,
        };
        assert_eq!(input.app_name, "");
        assert_eq!(input.domain, "");
        assert_eq!(input.port, 0);
    }

    // ── ProxyAppConfig ────────────────────────────────────────────────────

    #[test]
    fn app_config_construction() {
        let config = ProxyAppConfig {
            domains: vec!["example.com".into(), "www.example.com".into()],
            port: 8080,
            https: true,
        };
        assert_eq!(config.domains.len(), 2);
        assert_eq!(config.domains[0], "example.com");
        assert_eq!(config.port, 8080);
        assert!(config.https);
    }

    #[test]
    fn app_config_single_domain() {
        let config = ProxyAppConfig { domains: vec!["app.dev".into()], port: 3000, https: false };
        assert_eq!(config.domains.len(), 1);
        assert!(!config.https);
    }

    #[test]
    fn app_config_empty_domains() {
        let config = ProxyAppConfig { domains: vec![], port: 0, https: false };
        assert_eq!(config.domains, [] as [std::string::String; 0]);
        assert_eq!(config.port, 0);
    }

    #[test]
    fn app_config_clone() {
        let config = ProxyAppConfig { domains: vec!["a.com".into()], port: 443, https: true };
        let cloned = config.clone();
        assert_eq!(cloned.domains, config.domains);
    }

    #[test]
    fn app_config_debug() {
        let config = ProxyAppConfig { domains: vec!["x.io".into()], port: 9090, https: true };
        let dbg = format!("{config:?}");
        assert!(dbg.contains("x.io"));
    }

    #[test]
    fn app_config_port_boundary() {
        let config = ProxyAppConfig { domains: vec![], port: 65535, https: false };
        assert_eq!(config.port, 65535);
    }

    // ── ReverseProxy trait object ─────────────────────────────────────────

    // A minimal mock implementation for trait-object tests.
    struct MockProxy;

    impl ReverseProxy for MockProxy {
        fn proxy_type(&self) -> ProxyType {
            ProxyType::Traefik
        }
        fn container_name(&self) -> &'static str {
            "mock-proxy"
        }
        fn generate_labels(&self, _input: &ProxyLabelInput) -> HashMap<String, String> {
            HashMap::new()
        }
        fn write_initial_config(&self, _base_path: &Path) -> Result<(), ProxyError> {
            Ok(())
        }
        fn initial_config(&self) -> ProxyInitialConfig {
            ProxyInitialConfig::default()
        }
        fn container_spec(&self, _base_path: &Path, _network_name: &str) -> ProxyContainerSpec {
            ProxyContainerSpec {
                name: "mock".into(),
                image: "mock:latest".into(),
                env: HashMap::new(),
                labels: HashMap::new(),
                binds: vec![],
                port_bindings: vec![],
                network: None,
                restart_policy: None,
                cmd: vec![],
            }
        }
        fn write_app_config(
            &self,
            _base_path: &Path,
            _app_name: &str,
            _config: &ProxyAppConfig,
        ) -> Result<(), ProxyError> {
            Ok(())
        }
        fn remove_app_config(&self, _base_path: &Path, _app_name: &str) -> Result<(), ProxyError> {
            Ok(())
        }
        fn render_app_routes(
            &self,
            _routes: &ProxyAppRoutes,
        ) -> Result<Vec<ProxyConfigFile>, ProxyError> {
            Ok(Vec::new())
        }
        fn app_route_files(&self, _app_name: &str) -> Vec<PathBuf> {
            Vec::new()
        }
    }

    #[test]
    fn trait_object_boxed() {
        let proxy: Box<dyn ReverseProxy> = Box::new(MockProxy);
        assert_eq!(proxy.proxy_type(), ProxyType::Traefik);
        assert_eq!(proxy.container_name(), "mock-proxy");
    }

    #[test]
    fn trait_object_generate_labels_empty() {
        let proxy = MockProxy;
        let input = ProxyLabelInput {
            app_name: "test".into(),
            domain: "test.com".into(),
            port: 80,
            https: true,
        };
        let labels = proxy.generate_labels(&input);
        assert!(labels.is_empty());
    }

    #[test]
    fn trait_object_container_spec() {
        let proxy = MockProxy;
        let spec = proxy.container_spec(Path::new("/tmp"), "net");
        assert_eq!(spec.name, "mock");
        assert_eq!(spec.image, "mock:latest");
    }

    #[test]
    fn trait_object_write_initial_config_ok() {
        let proxy = MockProxy;
        assert!(proxy.write_initial_config(Path::new("/tmp")).is_ok());
    }

    #[test]
    fn trait_object_write_app_config_ok() {
        let proxy = MockProxy;
        let config = ProxyAppConfig { domains: vec!["a.com".into()], port: 80, https: true };
        assert!(proxy.write_app_config(Path::new("/tmp"), "app", &config).is_ok());
    }

    #[test]
    fn trait_object_remove_app_config_ok() {
        let proxy = MockProxy;
        assert!(proxy.remove_app_config(Path::new("/tmp"), "app").is_ok());
    }

    // ── Module-level re-export ────────────────────────────────────────────

    #[test]
    fn proxy_error_reexport() {
        use crate::ProxyError;
        let err = ProxyError::Yaml("re-export works".into());
        let msg = format!("{err}");
        assert!(msg.contains("re-export works"));
    }
}
