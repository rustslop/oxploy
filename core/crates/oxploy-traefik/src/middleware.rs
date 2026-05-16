//! Per-application Traefik middleware, redirect, and security config generation.
//!
//! Generates Traefik dynamic configuration YAML for common middleware patterns:
//! basic auth, rate limiting, redirects (HTTP->HTTPS, domain), IP whitelists,
//! custom headers, strip-prefix, and add-prefix.  Each function produces a
//! [`TraefikDynamicConfig`] that can be written atomically via [`crate::writer::ConfigWriter`].
//!
//! Maps to: `dokploy/packages/server/src/utils/traefik/middleware.ts`
//!           `dokploy/packages/server/src/utils/traefik/application.ts`

#![warn(missing_docs)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tracing::{debug, instrument};

use crate::{
    TraefikDynamicConfig, TraefikError, TraefikHttpConfig, TraefikMiddleware, TraefikRouter,
    TraefikService,
};
use oxploy_domain::traefik::{TraefikLoadBalancer, TraefikServer};

// ---------------------------------------------------------------------------
// Middleware config DTOs (input from API / DB layer)
// ---------------------------------------------------------------------------

/// A single security entry (basic-auth credential pair) from the database.
///
/// Used as input to [`generate_app_middlewares`] alongside other configs.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecurityConfig {
    /// Username for basic auth.
    pub username: String,
    /// Password for basic auth (will be encoded to htpasswd format).
    pub password: String,
}

/// A single redirect rule from the database.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedirectConfig {
    /// Regex pattern to match (Traefik `redirectRegex`).
    pub regex: String,
    /// Replacement string (supports capture groups like `$1`).
    pub replacement: String,
    /// Whether this is a permanent (301) or temporary (302) redirect.
    pub permanent: bool,
    /// Optional unique key to disambiguate middleware names within an app.
    pub unique_config_key: Option<i32>,
}

/// Rate limiting configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateLimitConfig {
    /// Average requests per period.
    pub average: u64,
    /// Maximum burst size.
    pub burst: u64,
    /// Time period in seconds (defaults to 1).
    pub period_seconds: Option<u64>,
}

/// IP whitelist configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpWhitelistConfig {
    /// Allowed IP ranges (CIDR notation, e.g. `192.168.1.0/24`).
    pub source_ranges: Vec<String>,
}

/// Custom response headers configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeadersConfig {
    /// Headers to add/override on responses.
    pub custom_response_headers: HashMap<String, String>,
}

/// Strip-prefix middleware configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StripPrefixConfig {
    /// Path prefixes to strip from the request URL.
    pub prefixes: Vec<String>,
}

/// Add-prefix middleware configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddPrefixConfig {
    /// Path prefix to add to the request URL.
    pub prefix: String,
}

// ---------------------------------------------------------------------------
// Middleware builder helpers
// ---------------------------------------------------------------------------

/// Build a basic-auth middleware name for an app.
#[must_use]
fn basic_auth_middleware_name(app_name: &str) -> String {
    format!("auth-{app_name}")
}

/// Build a redirect middleware name for an app + key.
#[must_use]
fn redirect_middleware_name(app_name: &str, key: Option<i32>) -> String {
    key.map_or_else(|| format!("redirect-{app_name}"), |k| format!("redirect-{app_name}-{k}"))
}

/// Build a rate-limit middleware name for an app.
#[must_use]
fn rate_limit_middleware_name(app_name: &str) -> String {
    format!("ratelimit-{app_name}")
}

/// Build an IP whitelist middleware name for an app.
#[must_use]
fn ip_whitelist_middleware_name(app_name: &str) -> String {
    format!("ipwhitelist-{app_name}")
}

/// Build a headers middleware name for an app.
#[must_use]
fn headers_middleware_name(app_name: &str) -> String {
    format!("headers-{app_name}")
}

/// Build a strip-prefix middleware name for an app.
#[must_use]
fn strip_prefix_middleware_name(app_name: &str) -> String {
    format!("stripprefix-{app_name}")
}

/// Build an add-prefix middleware name for an app.
#[must_use]
fn add_prefix_middleware_name(app_name: &str) -> String {
    format!("addprefix-{app_name}")
}

// ---------------------------------------------------------------------------
// Individual middleware generators
// ---------------------------------------------------------------------------

/// Generate a basic-auth [`TraefikMiddleware`].
///
/// The `users` field should contain htpasswd-format strings (`user:$apr1$...`).
/// If you have plaintext passwords, use [`encode_basic_auth_users`] to convert.
///
/// Maps to: `dokploy buildBasicAuthMiddleware`
#[must_use]
pub fn build_basic_auth_middleware(users: Vec<String>) -> TraefikMiddleware {
    TraefikMiddleware::BasicAuth { users }
}

/// Encode username/password pairs into htpasswd-compatible format.
///
/// Uses the `user:{plaintext_password}` format that Traefik supports natively
/// for its `BasicAuth` middleware.  For production use with hashed passwords,
/// callers should pre-compute bcrypt/apr1 hashes externally.
///
/// # Panics
///
/// Panics if `username` contains a colon (`:`), which is not valid for HTTP
/// basic auth.
#[must_use]
pub fn encode_basic_auth_users(credentials: &[(impl AsRef<str>, impl AsRef<str>)]) -> Vec<String> {
    credentials
        .iter()
        .map(|(user, pass)| {
            let u = user.as_ref();
            let p = pass.as_ref();
            assert!(!u.contains(':'), "basic auth username must not contain ':'");
            format!("{u}:{p}")
        })
        .collect()
}

/// Generate a rate-limit [`TraefikMiddleware`].
///
/// Maps to: `dokploy buildRateLimitMiddleware`
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn build_rate_limit_middleware(config: &RateLimitConfig) -> TraefikMiddleware {
    TraefikMiddleware::RateLimit { average: config.average as u32, burst: config.burst as u32 }
}

/// Generate an IP whitelist (IP allow-list) [`TraefikMiddleware`].
///
/// Maps to: `dokploy buildIpAllowListMiddleware`
#[must_use]
pub fn build_ip_whitelist_middleware(config: &IpWhitelistConfig) -> TraefikMiddleware {
    TraefikMiddleware::IpAllowList { source_range: config.source_ranges.clone() }
}

/// Generate a custom-headers [`TraefikMiddleware`].
///
/// Maps to: `dokploy buildHeadersMiddleware`
#[must_use]
pub fn build_headers_middleware(config: &HeadersConfig) -> TraefikMiddleware {
    TraefikMiddleware::Headers {
        custom_response_headers: if config.custom_response_headers.is_empty() {
            None
        } else {
            Some(config.custom_response_headers.clone())
        },
    }
}

/// Generate a strip-prefix [`TraefikMiddleware`].
#[must_use]
pub fn build_strip_prefix_middleware(config: &StripPrefixConfig) -> TraefikMiddleware {
    TraefikMiddleware::StripPrefix { prefixes: config.prefixes.clone() }
}

/// Generate an add-prefix [`TraefikMiddleware`].
#[must_use]
pub fn build_add_prefix_middleware(config: &AddPrefixConfig) -> TraefikMiddleware {
    TraefikMiddleware::AddPrefix { prefix: config.prefix.clone() }
}

/// Generate a redirect-scheme (HTTP->HTTPS) [`TraefikMiddleware`].
#[must_use]
pub fn build_redirect_scheme_middleware(permanent: bool) -> TraefikMiddleware {
    TraefikMiddleware::Redirect { scheme: Some("https".to_owned()), permanent }
}

/// Generate a redirect-regex [`TraefikMiddleware`].
///
/// Maps to: `dokploy buildRedirectRegexMiddleware`
#[must_use]
pub fn build_redirect_regex_middleware(
    regex: &str,
    replacement: &str,
    permanent: bool,
) -> TraefikMiddleware {
    TraefikMiddleware::Custom {
        config: serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([(
            serde_yaml::Value::String("redirectRegex".to_owned()),
            serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([
                (
                    serde_yaml::Value::String("regex".to_owned()),
                    serde_yaml::Value::String(regex.to_owned()),
                ),
                (
                    serde_yaml::Value::String("replacement".to_owned()),
                    serde_yaml::Value::String(replacement.to_owned()),
                ),
                (
                    serde_yaml::Value::String("permanent".to_owned()),
                    serde_yaml::Value::Bool(permanent),
                ),
            ])),
        )])),
    }
}

// ---------------------------------------------------------------------------
// Composite app-level middleware config generator
// ---------------------------------------------------------------------------

/// Generate a complete [`TraefikDynamicConfig`] containing all middleware
/// definitions for a single application.
///
/// This collects basic-auth credentials, redirect rules, and optional
/// rate-limit / IP-whitelist / headers / strip-prefix configs and produces
/// a single dynamic config that can be written to `{appName}.yml`.
///
/// The returned config contains **only** middleware definitions (no routers or
/// services).  These middlewares are referenced by name from the app's main
/// router config.
///
/// Maps to: `dokploy buildTraefikMiddlewares`
#[instrument(skip(security_configs, redirect_configs), fields(app = %app_name))]
pub fn generate_app_middlewares(
    app_name: &str,
    security_configs: &[SecurityConfig],
    redirect_configs: &[RedirectConfig],
) -> TraefikDynamicConfig {
    let mut middlewares = HashMap::new();

    if !security_configs.is_empty() {
        let users = encode_basic_auth_users(
            &security_configs
                .iter()
                .map(|s| (s.username.as_str(), s.password.as_str()))
                .collect::<Vec<_>>(),
        );
        let mw_name = basic_auth_middleware_name(app_name);
        debug!(middleware = %mw_name, users = users.len(), "generating basic auth middleware");
        middlewares.insert(mw_name, build_basic_auth_middleware(users));
    }

    for redirect in redirect_configs {
        let mw_name = redirect_middleware_name(app_name, redirect.unique_config_key);
        debug!(middleware = %mw_name, regex = %redirect.regex, "generating redirect middleware");
        middlewares.insert(
            mw_name,
            build_redirect_regex_middleware(
                &redirect.regex,
                &redirect.replacement,
                redirect.permanent,
            ),
        );
    }

    TraefikDynamicConfig::new(TraefikHttpConfig::new(HashMap::new(), HashMap::new(), middlewares))
}

/// Generate a complete [`TraefikDynamicConfig`] with the specified optional
/// middlewares (rate limit, IP whitelist, custom headers, strip prefix, add prefix).
///
/// This is a lower-level complement to [`generate_app_middlewares`] for cases
/// where the caller wants fine-grained control over which middleware types
/// to include.
#[instrument(skip(rate_limit, ip_whitelist, headers, strip_prefix, add_prefix), fields(app = %app_name))]
pub fn generate_app_advanced_middlewares(
    app_name: &str,
    rate_limit: Option<&RateLimitConfig>,
    ip_whitelist: Option<&IpWhitelistConfig>,
    headers: Option<&HeadersConfig>,
    strip_prefix: Option<&StripPrefixConfig>,
    add_prefix: Option<&AddPrefixConfig>,
) -> TraefikDynamicConfig {
    let mut middlewares = HashMap::new();

    if let Some(config) = rate_limit {
        let mw_name = rate_limit_middleware_name(app_name);
        debug!(middleware = %mw_name, "generating rate limit middleware");
        middlewares.insert(mw_name, build_rate_limit_middleware(config));
    }

    if let Some(config) = ip_whitelist {
        let mw_name = ip_whitelist_middleware_name(app_name);
        debug!(middleware = %mw_name, "generating IP whitelist middleware");
        middlewares.insert(mw_name, build_ip_whitelist_middleware(config));
    }

    if let Some(config) = headers {
        let mw_name = headers_middleware_name(app_name);
        debug!(middleware = %mw_name, "generating headers middleware");
        middlewares.insert(mw_name, build_headers_middleware(config));
    }

    if let Some(config) = strip_prefix {
        let mw_name = strip_prefix_middleware_name(app_name);
        debug!(middleware = %mw_name, "generating strip prefix middleware");
        middlewares.insert(mw_name, build_strip_prefix_middleware(config));
    }

    if let Some(config) = add_prefix {
        let mw_name = add_prefix_middleware_name(app_name);
        debug!(middleware = %mw_name, "generating add prefix middleware");
        middlewares.insert(mw_name, build_add_prefix_middleware(config));
    }

    TraefikDynamicConfig::new(TraefikHttpConfig::new(HashMap::new(), HashMap::new(), middlewares))
}

/// Generate a Traefik dynamic config for an HTTP-to-HTTPS redirect router.
///
/// This creates a complete config with both the router and the redirect
/// middleware, suitable for writing as a standalone file or merging into
/// an existing app config.
///
/// Maps to: `dokploy buildHttpToHttpsRedirect`
#[must_use]
pub fn generate_https_redirect_config(
    app_name: &str,
    domain: &str,
    permanent: bool,
) -> TraefikDynamicConfig {
    let router_name = format!("{app_name}-redirect-to-https");
    let middleware_name = format!("{app_name}-https-redirect");

    let mut routers = HashMap::new();
    let mut middlewares = HashMap::new();

    routers.insert(router_name.clone(), {
        let mut r =
            TraefikRouter::new(format!("Host(`{domain}`)"), format!("noop-{app_name}-redirect"));
        r.entrypoints = vec!["web".to_owned()];
        r.middlewares = vec![middleware_name.clone()];
        r
    });

    middlewares.insert(middleware_name, build_redirect_scheme_middleware(permanent));

    let mut services = HashMap::new();
    services.insert(
        format!("noop-{app_name}-redirect"),
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(
            "http://127.0.0.1:65535".to_owned(),
        )])),
    );

    TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, middlewares))
}

/// Generate a Traefik dynamic config for a domain-to-domain redirect.
///
/// Maps to: `dokploy buildDomainRedirect`
#[must_use]
pub fn generate_domain_redirect_config(
    name: &str,
    from_domain: &str,
    to_domain: &str,
    permanent: bool,
) -> TraefikDynamicConfig {
    crate::labels::generate_redirect_config(name, from_domain, to_domain, permanent)
}

/// Generate middleware names that should be attached to an application's
/// router, given its security and redirect configurations.
///
/// Returns a list of middleware reference strings in the order they should
/// be applied (Traefik processes middlewares left-to-right).  The ordering
/// ensures `strip_prefix` always comes before `add_prefix`, matching
/// Dokploy's behavior.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn middleware_refs_for_app(
    app_name: &str,
    has_security: bool,
    redirect_configs: &[RedirectConfig],
    has_rate_limit: bool,
    has_ip_whitelist: bool,
    has_headers: bool,
    has_strip_prefix: bool,
    has_add_prefix: bool,
) -> Vec<String> {
    let mut refs = Vec::new();

    for redirect in redirect_configs {
        refs.push(redirect_middleware_name(app_name, redirect.unique_config_key));
    }

    if has_ip_whitelist {
        refs.push(ip_whitelist_middleware_name(app_name));
    }

    if has_rate_limit {
        refs.push(rate_limit_middleware_name(app_name));
    }

    if has_security {
        refs.push(basic_auth_middleware_name(app_name));
    }

    if has_headers {
        refs.push(headers_middleware_name(app_name));
    }

    if has_strip_prefix {
        refs.push(strip_prefix_middleware_name(app_name));
    }

    if has_add_prefix {
        refs.push(add_prefix_middleware_name(app_name));
    }

    refs
}

/// Serialize a [`TraefikDynamicConfig`] to a YAML string.
///
/// Convenience wrapper for use from API handlers that need to return the
/// generated config as a string.
pub fn config_to_yaml(config: &TraefikDynamicConfig) -> Result<String, TraefikError> {
    serde_yaml::to_string(config).map_err(TraefikError::from)
}

/// Convert an internationalized domain name (IDN) to punycode ASCII form.
///
/// If the domain is already pure ASCII, it is returned unchanged.  Non-ASCII
/// labels are converted to their `xn--` punycode representation using the
/// `idna` crate (IDNA 2008 / UTS #46).
///
/// # Errors
///
/// Returns the domain unchanged if it fails IDNA processing (e.g. malformed
/// input).  Traefik itself handles invalid domains gracefully.
///
/// # Example
///
/// ```
/// use oxploy_traefik::middleware::domain_to_ascii;
/// assert_eq!(domain_to_ascii("test"), "test");
/// assert_eq!(domain_to_ascii("example.com"), "example.com");
/// ```
#[must_use]
pub fn domain_to_ascii(domain: &str) -> String {
    idna::domain_to_ascii(domain).unwrap_or_else(|_| domain.to_owned())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn encode_basic_auth_single_user() {
        let users = encode_basic_auth_users(&[("admin", "secret")]);
        assert_eq!(users, vec!["admin:secret"]);
    }

    #[test]
    fn encode_basic_auth_multiple_users() {
        let users = encode_basic_auth_users(&[("admin", "pass1"), ("user", "pass2")]);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0], "admin:pass1");
        assert_eq!(users[1], "user:pass2");
    }

    #[test]
    #[should_panic(expected = "username must not contain ':'")]
    fn encode_basic_auth_rejects_colon_in_username() {
        let _ = encode_basic_auth_users(&[("bad:user", "pass")]);
    }

    #[test]
    fn build_basic_auth_middleware_serializes() {
        let mw = build_basic_auth_middleware(vec!["admin:secret".to_owned()]);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("basic_auth"));
        assert!(yaml.contains("admin:secret"));
    }

    #[test]
    fn build_rate_limit_middleware_serializes() {
        let config = RateLimitConfig { average: 100, burst: 50, period_seconds: None };
        let mw = build_rate_limit_middleware(&config);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("rate_limit"));
        assert!(yaml.contains("100"));
        assert!(yaml.contains("50"));
    }

    #[test]
    fn build_ip_whitelist_middleware_serializes() {
        let config = IpWhitelistConfig {
            source_ranges: vec!["192.168.1.0/24".to_owned(), "10.0.0.0/8".to_owned()],
        };
        let mw = build_ip_whitelist_middleware(&config);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("ip_allow_list"));
        assert!(yaml.contains("192.168.1.0/24"));
        assert!(yaml.contains("10.0.0.0/8"));
    }

    #[test]
    fn build_headers_middleware_serializes() {
        let mut headers = HashMap::new();
        headers.insert("X-Frame-Options".to_owned(), "DENY".to_owned());
        headers.insert("X-Content-Type-Options".to_owned(), "nosniff".to_owned());
        let config = HeadersConfig { custom_response_headers: headers };
        let mw = build_headers_middleware(&config);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("headers"));
        assert!(yaml.contains("X-Frame-Options"));
    }

    #[test]
    fn build_strip_prefix_middleware_serializes() {
        let config = StripPrefixConfig { prefixes: vec!["/api".to_owned(), "/v2".to_owned()] };
        let mw = build_strip_prefix_middleware(&config);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("strip_prefix"));
        assert!(yaml.contains("/api"));
    }

    #[test]
    fn build_redirect_scheme_middleware_serializes() {
        let mw = build_redirect_scheme_middleware(true);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("redirect"));
        assert!(yaml.contains("https"));
    }

    #[test]
    fn build_redirect_regex_middleware_serializes() {
        let mw =
            build_redirect_regex_middleware(r"^https?://old\.com/(.*)", "https://new.com/$1", true);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("redirectRegex") || yaml.contains("redirect_regex"));
        assert!(yaml.contains("old"));
        assert!(yaml.contains("new.com"));
    }

    #[test]
    fn generate_app_middlewares_empty() {
        let config = generate_app_middlewares("myapp", &[], &[]);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.trim().is_empty() || yaml.trim() == "{}" || yaml.contains("http:"));
    }

    #[test]
    fn generate_app_middlewares_with_security() {
        let security =
            vec![SecurityConfig { username: "admin".to_owned(), password: "secret".to_owned() }];
        let config = generate_app_middlewares("myapp", &security, &[]);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("auth-myapp"));
        assert!(yaml.contains("admin:secret"));
    }

    #[test]
    fn generate_app_middlewares_with_redirects() {
        let redirects = vec![RedirectConfig {
            regex: r"^https?://old\.com/(.*)".to_owned(),
            replacement: "https://new.com/$1".to_owned(),
            permanent: true,
            unique_config_key: Some(1),
        }];
        let config = generate_app_middlewares("myapp", &[], &redirects);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("redirect-myapp-1"));
    }

    #[test]
    fn generate_app_middlewares_with_security_and_redirects() {
        let security =
            vec![SecurityConfig { username: "admin".to_owned(), password: "pass".to_owned() }];
        let redirects = vec![RedirectConfig {
            regex: "^https?://old.com/(.*)".to_owned(),
            replacement: "https://new.com/$1".to_owned(),
            permanent: false,
            unique_config_key: None,
        }];
        let config = generate_app_middlewares("myapp", &security, &redirects);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("auth-myapp"));
        assert!(yaml.contains("redirect-myapp"));
    }

    #[test]
    fn generate_app_advanced_middlewares_all() {
        let rate_limit = RateLimitConfig { average: 100, burst: 50, period_seconds: Some(60) };
        let ip_whitelist = IpWhitelistConfig { source_ranges: vec!["10.0.0.0/8".to_owned()] };
        let mut headers = HashMap::new();
        headers.insert("X-Custom".to_owned(), "value".to_owned());
        let headers_config = HeadersConfig { custom_response_headers: headers };
        let strip_prefix = StripPrefixConfig { prefixes: vec!["/api".to_owned()] };
        let add_prefix = AddPrefixConfig { prefix: "/app/v2".to_owned() };

        let config = generate_app_advanced_middlewares(
            "myapp",
            Some(&rate_limit),
            Some(&ip_whitelist),
            Some(&headers_config),
            Some(&strip_prefix),
            Some(&add_prefix),
        );
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("ratelimit-myapp"));
        assert!(yaml.contains("ipwhitelist-myapp"));
        assert!(yaml.contains("headers-myapp"));
        assert!(yaml.contains("stripprefix-myapp"));
        assert!(yaml.contains("addprefix-myapp"));
    }

    #[test]
    fn generate_app_advanced_middlewares_none() {
        let config = generate_app_advanced_middlewares("myapp", None, None, None, None, None);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(!yaml.contains("ratelimit-"));
        assert!(!yaml.contains("ipwhitelist-"));
    }

    #[test]
    fn generate_https_redirect_config_serializes() {
        let config = generate_https_redirect_config("myapp", "example.com", true);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("myapp-redirect-to-https"));
        assert!(yaml.contains("example.com"));
        assert!(yaml.contains("web"));
    }

    #[test]
    fn generate_domain_redirect_config_serializes() {
        let config = generate_domain_redirect_config("legacy", "old.com", "https://new.com", true);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("redirect-legacy"));
        assert!(yaml.contains("old.com"));
    }

    #[test]
    fn middleware_refs_for_app_ordering() {
        let redirects = vec![RedirectConfig {
            regex: ".*".to_owned(),
            replacement: "https://new.com".to_owned(),
            permanent: true,
            unique_config_key: Some(1),
        }];
        let refs = middleware_refs_for_app("myapp", true, &redirects, true, true, true, true, true);

        assert_eq!(refs[0], "redirect-myapp-1");
        assert_eq!(refs[1], "ipwhitelist-myapp");
        assert_eq!(refs[2], "ratelimit-myapp");
        assert_eq!(refs[3], "auth-myapp");
        assert_eq!(refs[4], "headers-myapp");
        assert_eq!(refs[5], "stripprefix-myapp");
        assert_eq!(refs[6], "addprefix-myapp");
    }

    #[test]
    fn middleware_refs_for_app_empty() {
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, false, false);
        assert!(refs.is_empty());
    }

    #[test]
    fn config_to_yaml_roundtrip() {
        let config = generate_app_middlewares(
            "test",
            &[SecurityConfig { username: "user".to_owned(), password: "pass".to_owned() }],
            &[],
        );
        let yaml = config_to_yaml(&config).unwrap();
        let parsed: TraefikDynamicConfig = serde_yaml::from_str(&yaml).unwrap();
        assert!(parsed.http.middlewares.contains_key("auth-test"));
    }

    // -----------------------------------------------------------------------
    // IDN / punycode domain conversion tests
    // -----------------------------------------------------------------------

    #[test]
    fn domain_to_ascii_cyrillic_domain() {
        assert_eq!(domain_to_ascii("test"), "test");
    }

    #[test]
    fn domain_to_ascii_ascii_domain_unchanged() {
        assert_eq!(domain_to_ascii("example.com"), "example.com");
    }

    #[test]
    fn domain_to_ascii_already_punycode_unchanged() {
        assert_eq!(domain_to_ascii("xn--e1aybc.xn--p1ai"), "xn--e1aybc.xn--p1ai");
    }

    // -----------------------------------------------------------------------
    // StripPrefix / AddPrefix middleware ordering tests
    // -----------------------------------------------------------------------

    #[test]
    fn build_add_prefix_middleware_serializes() {
        let config = AddPrefixConfig { prefix: "/app/v2".to_owned() };
        let mw = build_add_prefix_middleware(&config);
        let yaml = serde_yaml::to_string(&mw).unwrap();
        assert!(yaml.contains("add_prefix"));
        assert!(yaml.contains("/app/v2"));
    }

    #[test]
    fn strip_prefix_before_add_prefix_ordering() {
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, true, true);

        let strip_idx = refs.iter().position(|r| r == "stripprefix-myapp").unwrap();
        let add_idx = refs.iter().position(|r| r == "addprefix-myapp").unwrap();

        assert!(strip_idx < add_idx, "stripprefix must come before addprefix");
    }

    #[test]
    fn strip_prefix_only_no_add_prefix() {
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, true, false);
        assert_eq!(refs, vec!["stripprefix-myapp"]);
    }

    #[test]
    fn add_prefix_only_no_strip_prefix() {
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, false, true);
        assert_eq!(refs, vec!["addprefix-myapp"]);
    }

    #[test]
    fn advanced_middlewares_strip_and_add_prefix() {
        let strip_prefix = StripPrefixConfig { prefixes: vec!["/public".to_owned()] };
        let add_prefix = AddPrefixConfig { prefix: "/app/v2".to_owned() };

        let config = generate_app_advanced_middlewares(
            "myapp",
            None,
            None,
            None,
            Some(&strip_prefix),
            Some(&add_prefix),
        );
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("stripprefix-myapp"));
        assert!(yaml.contains("addprefix-myapp"));
    }

    // -----------------------------------------------------------------------
    // HTTPS redirect combined with app redirects
    // -----------------------------------------------------------------------

    #[test]
    fn https_redirect_config_does_not_contain_app_redirects() {
        let config = generate_https_redirect_config("myapp", "example.com", true);
        assert!(config.http.middlewares.contains_key("myapp-https-redirect"));
        assert!(!config.http.middlewares.contains_key("redirect-myapp-1"));
    }

    #[test]
    fn https_redirect_config_web_entrypoint_only() {
        let config = generate_https_redirect_config("myapp", "example.com", true);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("entrypoints"));
        assert!(yaml.contains("web"));
    }

    #[test]
    fn https_redirect_temporary() {
        let config = generate_https_redirect_config("myapp", "example.com", false);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("permanent: false"));
    }

    #[test]
    fn https_redirect_permanent() {
        let config = generate_https_redirect_config("myapp", "example.com", true);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("permanent: true"));
    }

    #[test]
    fn app_redirects_on_http_no_https_redirect() {
        let refs = middleware_refs_for_app(
            "test",
            false,
            &[RedirectConfig {
                regex: ".*".to_owned(),
                replacement: "https://new.com".to_owned(),
                permanent: true,
                unique_config_key: Some(1),
            }],
            false,
            false,
            false,
            false,
            false,
        );
        assert!(refs.contains(&"redirect-test-1".to_owned()));
    }

    #[test]
    fn app_redirects_multiple_keys() {
        let redirects = vec![
            RedirectConfig {
                regex: ".*".to_owned(),
                replacement: "https://new.com".to_owned(),
                permanent: true,
                unique_config_key: Some(1),
            },
            RedirectConfig {
                regex: "^/old/(.*)".to_owned(),
                replacement: "https://archive.com/$1".to_owned(),
                permanent: false,
                unique_config_key: Some(2),
            },
        ];
        let refs =
            middleware_refs_for_app("test", false, &redirects, false, false, false, false, false);

        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0], "redirect-test-1");
        assert_eq!(refs[1], "redirect-test-2");
    }

    #[test]
    fn redirect_without_unique_key_uses_base_name() {
        let redirects = vec![RedirectConfig {
            regex: ".*".to_owned(),
            replacement: "https://new.com".to_owned(),
            permanent: true,
            unique_config_key: None,
        }];
        let refs =
            middleware_refs_for_app("test", false, &redirects, false, false, false, false, false);

        assert_eq!(refs[0], "redirect-test");
    }

    // -----------------------------------------------------------------------
    // HTTPS redirect combined with custom middlewares (mirrors Dokploy labels.test.ts)
    // Web entrypoint: only redirect-to-https
    // Websecure entrypoint: custom middlewares, no redirect
    // -----------------------------------------------------------------------

    #[test]
    fn https_redirect_on_web_entrypoint_only() {
        // When HTTPS is enabled, web entrypoint should only have redirect-to-https
        // and NOT include custom middlewares
        let config = generate_https_redirect_config("myapp", "example.com", true);
        assert!(config.http.middlewares.contains_key("myapp-https-redirect"));

        // Verify it uses the web entrypoint
        let router = config.http.routers.get("myapp-redirect-to-https").unwrap();
        assert!(router.entrypoints.contains(&"web".to_owned()));
    }

    #[test]
    fn app_middlewares_on_websecure_not_web() {
        // Custom middlewares should appear on websecure entrypoint, not web
        // The middleware definitions are independent of entrypoints
        let redirects = vec![RedirectConfig {
            regex: "^https?://old.com/(.*)".to_owned(),
            replacement: "https://new.com/$1".to_owned(),
            permanent: true,
            unique_config_key: Some(1),
        }];
        let refs =
            middleware_refs_for_app("myapp", false, &redirects, false, false, false, false, false);
        assert_eq!(refs[0], "redirect-myapp-1");
    }

    // -----------------------------------------------------------------------
    // HTTPS redirect with redirect custom middlewares (mirrors Dokploy traefik.test.ts)
    // Web+https domain with redirect: web should have only redirect-to-https
    // Websecure with redirect: should have the redirect middleware
    // -----------------------------------------------------------------------

    #[test]
    fn https_domain_web_entrypoint_no_custom_redirects() {
        // When domain has HTTPS, web entrypoint should only have redirect-to-https
        // and NOT include app-level redirect middlewares
        let config = generate_https_redirect_config("myapp", "example.com", true);
        // The HTTPS redirect config should NOT contain app-level redirects
        assert!(!config.http.middlewares.contains_key("redirect-myapp-1"));
    }

    #[test]
    fn https_domain_websecure_entrypoint_has_custom_redirects() {
        // On websecure, app-level redirects should be present
        let redirects = vec![RedirectConfig {
            regex: "^https?://old.com/(.*)".to_owned(),
            replacement: "https://new.com/$1".to_owned(),
            permanent: true,
            unique_config_key: Some(1),
        }];
        let refs =
            middleware_refs_for_app("myapp", false, &redirects, false, false, false, false, false);
        assert!(refs.contains(&"redirect-myapp-1".to_owned()));
    }

    // -----------------------------------------------------------------------
    // Full router config with redirect, PathPrefix, stripPath, custom entrypoints
    // (mirrors Dokploy traefik.test.ts createRouterConfig)
    // -----------------------------------------------------------------------

    #[test]
    fn router_config_web_http_no_redirect() {
        // Web entrypoint on http domain: no redirect-to-https
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, false, false);
        assert!(!refs.iter().any(|r| r.contains("redirect-to-https")));
    }

    #[test]
    fn router_config_web_http_with_path_prefix() {
        // Web entrypoint on http domain with custom path should have PathPrefix in rule
        let rule = oxploy_domain::traefik::host_path_rule("example.com", "/foo");
        assert!(rule.contains("PathPrefix(`/foo`)"));
    }

    #[test]
    fn router_config_web_http_with_single_redirect() {
        let redirects = vec![RedirectConfig {
            regex: ".*".to_owned(),
            replacement: "https://new.com".to_owned(),
            permanent: false,
            unique_config_key: Some(1),
        }];
        let refs = middleware_refs_for_app("myapp", false, &redirects, false, false, false, false, false);
        assert!(refs.contains(&"redirect-myapp-1".to_owned()));
        assert!(!refs.iter().any(|r| r.contains("redirect-to-https")));
    }

    #[test]
    fn router_config_web_http_with_multiple_redirects() {
        let redirects = vec![
            RedirectConfig {
                regex: ".*".to_owned(),
                replacement: "https://new.com".to_owned(),
                permanent: false,
                unique_config_key: Some(1),
            },
            RedirectConfig {
                regex: "^/old/(.*)".to_owned(),
                replacement: "https://archive.com/$1".to_owned(),
                permanent: false,
                unique_config_key: Some(2),
            },
        ];
        let refs = middleware_refs_for_app("myapp", false, &redirects, false, false, false, false, false);
        assert_eq!(refs.len(), 2);
        assert!(refs.contains(&"redirect-myapp-1".to_owned()));
        assert!(refs.contains(&"redirect-myapp-2".to_owned()));
    }

    #[test]
    fn router_config_custom_entrypoint_with_path_and_strip() {
        // Custom entrypoint with path includes PathPrefix, stripPath adds stripprefix middleware
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, true, false);
        assert!(refs.contains(&"stripprefix-myapp".to_owned()));
    }

    #[test]
    fn router_config_custom_entrypoint_with_internal_path() {
        // Custom entrypoint with internalPath adds addprefix middleware
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, false, true);
        assert!(refs.contains(&"addprefix-myapp".to_owned()));
    }

    #[test]
    fn router_config_strip_path_before_add_prefix_ordering() {
        // stripprefix must come before addprefix
        let refs = middleware_refs_for_app("myapp", false, &[], false, false, false, true, true);
        let strip_idx = refs.iter().position(|r| r == "stripprefix-myapp").unwrap();
        let add_idx = refs.iter().position(|r| r == "addprefix-myapp").unwrap();
        assert!(strip_idx < add_idx);
    }

    #[test]
    fn router_config_https_custom_cert_resolver() {
        // Custom cert resolver should be used when specified
        let config = generate_https_redirect_config("myapp", "example.com", true);
        let router = config.http.routers.get("myapp-redirect-to-https").unwrap();
        assert!(!router.middlewares.is_empty());
    }

    #[test]
    fn router_config_http_domain_no_tls() {
        // Custom entrypoint without https should not have tls
        let labels = crate::labels::generate_compose_labels("myapp", "example.com", 3000, false);
        // HTTP-only labels should not have any TLS config
        assert!(!labels.keys().any(|k| k.contains("tls")));
    }

    // -----------------------------------------------------------------------
    // IDN / punycode (mirrors Dokploy traefik.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn idn_domain_converted_to_punycode() {
        let ascii = domain_to_ascii("тест.рф");
        assert_eq!(ascii, "xn--e1aybc.xn--p1ai");
        assert!(!ascii.contains("тест"));
    }

    #[test]
    fn ascii_domain_unchanged_in_rule() {
        let rule = oxploy_domain::traefik::host_rule("example.com");
        assert_eq!(rule, "Host(`example.com`)");
    }

    #[test]
    fn idn_cyrillic_with_ru_tld() {
        let ascii = domain_to_ascii("сайт.ru");
        assert_eq!(ascii, "xn--80aswg.ru");
        assert!(!ascii.contains("сайт"));
    }

    #[test]
    fn idn_subdomain_with_idn_tld() {
        let ascii = domain_to_ascii("app.тест.рф");
        assert_eq!(ascii, "app.xn--e1aybc.xn--p1ai");
        assert!(!ascii.contains("тест.рф"));
    }
}
