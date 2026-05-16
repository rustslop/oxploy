//! Traefik reverse-proxy configuration types.
//!
//! Provides domain types for generating Traefik dynamic configuration
//! (routers, services, middlewares) and label helpers for Docker Swarm / Compose.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::types::{CertificateType, DomainType};

// ---------------------------------------------------------------------------
// Traefik Labels
// ---------------------------------------------------------------------------

/// Helper to generate Traefik Docker labels for a service.
#[derive(Debug, Clone)]
pub struct TraefikLabels {
    /// The application/service name used as a prefix.
    app_name: String,
    /// The port the container listens on internally.
    internal_port: u16,
    /// Whether to enable TLS via Let's Encrypt.
    https: bool,
    /// The external hostname (domain).
    host: Option<String>,
    /// Optional path prefix to strip.
    strip_path: bool,
    /// Optional internal path for the service.
    internal_path: String,
    /// Optional custom entry point.
    custom_entrypoint: Option<String>,
    /// Certificate type for TLS configuration.
    certificate_type: CertificateType,
    /// Optional custom certificate resolver name.
    custom_cert_resolver: Option<String>,
    /// Optional middleware names to attach to the router.
    middlewares: Vec<String>,
}

impl TraefikLabels {
    /// Create a new label generator for the given application.
    #[must_use]
    pub fn new(app_name: String, internal_port: u16) -> Self {
        Self {
            app_name,
            internal_port,
            https: false,
            host: None,
            strip_path: false,
            internal_path: "/".to_owned(),
            custom_entrypoint: None,
            certificate_type: CertificateType::None,
            custom_cert_resolver: None,
            middlewares: Vec::new(),
        }
    }

    /// Set the external hostname.
    #[must_use]
    pub fn with_host(mut self, host: String) -> Self {
        self.host = Some(host);
        self
    }

    /// Enable or disable HTTPS.
    #[must_use]
    pub const fn with_https(mut self, enabled: bool) -> Self {
        self.https = enabled;
        self
    }

    /// Set whether to strip the URL path prefix.
    #[must_use]
    pub const fn with_strip_path(mut self, strip: bool) -> Self {
        self.strip_path = strip;
        self
    }

    /// Set the internal path for the service.
    #[must_use]
    pub fn with_internal_path(mut self, path: String) -> Self {
        self.internal_path = path;
        self
    }

    /// Set a custom Traefik entry point.
    #[must_use]
    pub fn with_entrypoint(mut self, entrypoint: String) -> Self {
        self.custom_entrypoint = Some(entrypoint);
        self
    }

    /// Set the certificate type.
    #[must_use]
    pub const fn with_certificate_type(mut self, cert_type: CertificateType) -> Self {
        self.certificate_type = cert_type;
        self
    }

    /// Set a custom certificate resolver name.
    #[must_use]
    pub fn with_custom_cert_resolver(mut self, resolver: String) -> Self {
        self.custom_cert_resolver = Some(resolver);
        self
    }

    /// Add middleware(s) to the router.
    #[must_use]
    pub fn with_middlewares(mut self, middlewares: Vec<String>) -> Self {
        self.middlewares = middlewares;
        self
    }

    /// Generate Docker labels for Traefik configuration.
    ///
    /// Returns a map of label key -> label value suitable for Docker Swarm
    /// service deployment or docker-compose labels.
    #[must_use]
    pub fn generate(&self) -> HashMap<String, String> {
        let mut labels = HashMap::new();
        let router = format!("oxploy-{}", self.app_name);

        // Enable Traefik for this service
        labels.insert("traefik.enable".to_owned(), "true".to_owned());

        // Router configuration
        labels.insert(
            format!("traefik.http.routers.{router}.rule"),
            format!("Host(`{}`)", self.host.as_deref().unwrap_or("localhost")),
        );

        // Entry point
        let entrypoint = self.custom_entrypoint.as_deref().unwrap_or(if self.https {
            "websecure"
        } else {
            "web"
        });
        labels.insert(format!("traefik.http.routers.{router}.entrypoints"), entrypoint.to_owned());

        // TLS configuration
        if self.https && self.certificate_type != CertificateType::None {
            labels.insert(format!("traefik.http.routers.{router}.tls"), "true".to_owned());

            if self.certificate_type == CertificateType::Letsencrypt {
                let resolver = self.custom_cert_resolver.as_deref().unwrap_or("letsencrypt");
                labels.insert(
                    format!("traefik.http.routers.{router}.tls.certresolver"),
                    resolver.to_owned(),
                );
            }
        }

        // Service configuration
        let service_name = format!("{router}-service");
        labels.insert(format!("traefik.http.routers.{router}.service"), service_name.clone());

        labels.insert(
            format!("traefik.http.services.{service_name}.loadbalancer.server.port"),
            self.internal_port.to_string(),
        );

        // Internal path prefix
        if self.internal_path != "/" {
            labels.insert(
                format!("traefik.http.services.{service_name}.loadbalancer.server.scheme"),
                "http".to_owned(),
            );
        }

        // Strip path middleware
        if self.strip_path {
            let strip_mw = format!("{router}-strip");
            labels.insert(
                format!("traefik.http.middlewares.{strip_mw}.stripPrefix.prefixes"),
                self.internal_path.clone(),
            );
            Self::append_middleware(&mut labels, &router, &strip_mw);
        }

        // Custom middlewares
        for mw in &self.middlewares {
            Self::append_middleware(&mut labels, &router, mw);
        }

        labels
    }

    fn append_middleware(labels: &mut HashMap<String, String>, router: &str, middleware: &str) {
        let key = format!("traefik.http.routers.{router}.middlewares");
        let current = labels.get(&key).cloned().unwrap_or_default();
        if current.is_empty() {
            labels.insert(key, middleware.to_owned());
        } else {
            labels.insert(key, format!("{current},{middleware}"));
        }
    }
}

// ---------------------------------------------------------------------------
// Traefik Dynamic Configuration Types
// ---------------------------------------------------------------------------

/// A Traefik HTTP router configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikRouter {
    /// Router entry points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entrypoints: Vec<String>,
    /// Routing rule (e.g., `Host(\`example.com\`)`).
    pub rule: String,
    /// Name of the associated service.
    pub service: String,
    /// TLS configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<TraefikTlsConfig>,
    /// Middleware names attached to this router.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub middlewares: Vec<String>,
}

impl TraefikRouter {
    /// Create a new router with the given rule and service.
    #[must_use]
    pub const fn new(rule: String, service: String) -> Self {
        Self { entrypoints: Vec::new(), rule, service, tls: None, middlewares: Vec::new() }
    }
}

/// TLS configuration for a Traefik router.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikTlsConfig {
    /// Whether TLS is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Certificate resolver name (e.g., "letsencrypt").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_resolver: Option<String>,
}

impl TraefikTlsConfig {
    /// Create a TLS config with the given certificate resolver.
    #[must_use]
    pub fn letsencrypt() -> Self {
        Self { enabled: true, cert_resolver: Some("letsencrypt".to_owned()) }
    }
}

const fn default_true() -> bool {
    true
}

/// A Traefik HTTP service configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikService {
    /// Load balancer configuration.
    pub load_balancer: TraefikLoadBalancer,
}

impl TraefikService {
    /// Create a new service with the given load balancer.
    #[must_use]
    pub const fn new(load_balancer: TraefikLoadBalancer) -> Self {
        Self { load_balancer }
    }
}

/// Load balancer configuration for a Traefik service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikLoadBalancer {
    /// List of backend servers.
    pub servers: Vec<TraefikServer>,
    /// Optional health check configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_check: Option<TraefikHealthCheck>,
}

impl TraefikLoadBalancer {
    /// Create a new load balancer with the given servers.
    #[must_use]
    pub const fn new(servers: Vec<TraefikServer>) -> Self {
        Self { servers, health_check: None }
    }
}

/// A single backend server in a Traefik load balancer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikServer {
    /// The URL of the backend server.
    pub url: String,
}

impl TraefikServer {
    /// Create a new server with the given URL.
    #[must_use]
    pub const fn new(url: String) -> Self {
        Self { url }
    }
}

/// Health check configuration for a Traefik service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikHealthCheck {
    /// HTTP path to check.
    pub path: String,
    /// Interval between health checks.
    #[serde(default = "default_interval")]
    pub interval: String,
    /// Timeout for each health check.
    #[serde(default = "default_timeout")]
    pub timeout: String,
}

fn default_interval() -> String {
    "30s".to_owned()
}

fn default_timeout() -> String {
    "5s".to_owned()
}

// ---------------------------------------------------------------------------
// Traefik Middleware Types
// ---------------------------------------------------------------------------

/// A Traefik middleware definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum TraefikMiddleware {
    /// Strip path prefix middleware.
    StripPrefix {
        /// The prefix to strip.
        prefixes: Vec<String>,
    },
    /// Add path prefix middleware.
    AddPrefix {
        /// The prefix to add.
        prefix: String,
    },
    /// Add response header middleware.
    Headers {
        /// Custom response headers to add.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_response_headers: Option<HashMap<String, String>>,
    },
    /// Basic authentication middleware.
    BasicAuth {
        /// Base64-encoded credentials (user:password pairs).
        users: Vec<String>,
    },
    /// Rate limiting middleware.
    RateLimit {
        /// Rate limit average.
        average: u32,
        /// Rate limit burst.
        burst: u32,
    },
    /// IP allow/deny list middleware.
    IpAllowList {
        /// Source IP ranges to allow.
        source_range: Vec<String>,
    },
    /// Redirect middleware.
    Redirect {
        /// Redirect scheme.
        scheme: Option<String>,
        /// Permanent redirect (301 vs 302).
        permanent: bool,
    },
    /// Custom / passthrough middleware.
    Custom {
        /// Arbitrary middleware configuration.
        config: serde_yaml::Value,
    },
}

/// Complete Traefik dynamic configuration file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikDynamicConfig {
    /// HTTP section.
    #[serde(default, skip_serializing_if = "TraefikHttpConfig::is_empty")]
    pub http: TraefikHttpConfig,
}

impl TraefikDynamicConfig {
    /// Create a new dynamic config with the given HTTP configuration.
    #[must_use]
    pub const fn new(http: TraefikHttpConfig) -> Self {
        Self { http }
    }
}

/// HTTP section of Traefik dynamic configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraefikHttpConfig {
    /// HTTP routers.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub routers: HashMap<String, TraefikRouter>,
    /// HTTP services.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub services: HashMap<String, TraefikService>,
    /// HTTP middlewares.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub middlewares: HashMap<String, TraefikMiddleware>,
}

impl TraefikHttpConfig {
    /// Returns true if all sub-fields are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.routers.is_empty() && self.services.is_empty() && self.middlewares.is_empty()
    }

    /// Create a new HTTP config with the given routers, services, and middlewares.
    #[must_use]
    pub const fn new(
        routers: HashMap<String, TraefikRouter>,
        services: HashMap<String, TraefikService>,
        middlewares: HashMap<String, TraefikMiddleware>,
    ) -> Self {
        Self { routers, services, middlewares }
    }
}

// ---------------------------------------------------------------------------
// Helper functions
// ---------------------------------------------------------------------------

/// Build a Traefik `Host(...)` rule for the given domain.
#[must_use]
pub fn host_rule(domain: &str) -> String {
    format!("Host(`{domain}`)")
}

/// Build a Traefik `Host(...)` + `PathPrefix(...)` rule.
#[must_use]
pub fn host_path_rule(domain: &str, path: &str) -> String {
    format!("Host(`{domain}`) && PathPrefix(`{path}`)")
}

/// Build a Traefik middleware name for an application.
#[must_use]
pub fn middleware_name(app_name: &str, kind: &str) -> String {
    format!("oxploy-{app_name}-{kind}")
}

/// Determine the Traefik entrypoint based on HTTPS setting.
#[must_use]
pub const fn entrypoint(https: bool) -> &'static str {
    if https { "websecure" } else { "web" }
}

/// Build the router name for a given domain type and identifier.
#[must_use]
pub fn router_name(domain_type: DomainType, app_name: &str, idx: usize) -> String {
    let prefix = match domain_type {
        DomainType::Application => "app",
        DomainType::Compose => "cmp",
        DomainType::Preview => "prv",
    };
    format!("oxploy-{prefix}-{app_name}-{idx}")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_traefik_labels_basic() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .generate();

        assert_eq!(labels.get("traefik.enable").unwrap(), "true");
    }

    #[test]
    fn test_traefik_labels_with_https() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_https(true)
            .with_certificate_type(CertificateType::Letsencrypt)
            .generate();

        assert_eq!(labels.get("traefik.http.routers.oxploy-myapp.tls").unwrap(), "true");
    }

    #[test]
    fn test_host_rule() {
        assert_eq!(host_rule("example.com"), "Host(`example.com`)");
    }

    #[test]
    fn test_host_path_rule() {
        assert_eq!(
            host_path_rule("example.com", "/api"),
            "Host(`example.com`) && PathPrefix(`/api`)"
        );
    }

    #[test]
    fn test_entrypoint() {
        assert_eq!(entrypoint(false), "web");
        assert_eq!(entrypoint(true), "websecure");
    }

    #[test]
    fn test_dynamic_config_serialization() {
        let mut config = TraefikDynamicConfig::default();
        config.http.routers.insert(
            "test-router".to_owned(),
            TraefikRouter {
                entrypoints: vec!["web".to_owned()],
                rule: host_rule("example.com"),
                service: "test-service".to_owned(),
                tls: None,
                middlewares: vec![],
            },
        );

        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("test-router"));
    }

    // -----------------------------------------------------------------------
    // Custom entrypoint tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_custom_entrypoint_http() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_entrypoint("custom".to_owned())
            .generate();

        assert_eq!(labels.get("traefik.http.routers.oxploy-myapp.entrypoints").unwrap(), "custom");
    }

    #[test]
    fn test_custom_entrypoint_overrides_https_default() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_https(true)
            .with_entrypoint("custom".to_owned())
            .generate();

        assert_eq!(labels.get("traefik.http.routers.oxploy-myapp.entrypoints").unwrap(), "custom");
    }

    #[test]
    fn test_custom_entrypoint_no_tls_when_not_https() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_entrypoint("custom".to_owned())
            .with_certificate_type(CertificateType::Letsencrypt)
            .generate();

        assert!(!labels.contains_key("traefik.http.routers.oxploy-myapp.tls"));
    }

    #[test]
    fn test_custom_entrypoint_with_https_and_letsencrypt() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_https(true)
            .with_entrypoint("custom".to_owned())
            .with_certificate_type(CertificateType::Letsencrypt)
            .generate();

        assert_eq!(labels.get("traefik.http.routers.oxploy-myapp.entrypoints").unwrap(), "custom");
        assert_eq!(
            labels.get("traefik.http.routers.oxploy-myapp.tls.certresolver").unwrap(),
            "letsencrypt"
        );
    }

    #[test]
    fn test_custom_entrypoint_with_custom_cert_resolver() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_https(true)
            .with_entrypoint("custom".to_owned())
            .with_certificate_type(CertificateType::Letsencrypt)
            .with_custom_cert_resolver("myresolver".to_owned())
            .generate();

        // Custom cert resolver overrides the default "letsencrypt"
        assert_eq!(
            labels.get("traefik.http.routers.oxploy-myapp.tls.certresolver").unwrap(),
            "myresolver"
        );
    }

    #[test]
    fn test_custom_entrypoint_with_strip_path() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_entrypoint("custom".to_owned())
            .with_strip_path(true)
            .with_internal_path("/api".to_owned())
            .generate();

        let mw_key = "traefik.http.routers.oxploy-myapp.middlewares";
        assert!(labels.contains_key(mw_key));
        assert!(labels.get(mw_key).unwrap().contains("oxploy-myapp-strip"));
    }

    // -----------------------------------------------------------------------
    // StripPath middleware in TraefikLabels
    // -----------------------------------------------------------------------

    #[test]
    fn test_strip_path_generates_middleware() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_strip_path(true)
            .with_internal_path("/api".to_owned())
            .generate();

        let strip_key = "traefik.http.middlewares.oxploy-myapp-strip.stripPrefix.prefixes";
        assert!(labels.contains_key(strip_key));
        assert_eq!(labels.get(strip_key).unwrap(), "/api");
    }

    #[test]
    fn test_no_strip_path_when_disabled() {
        let labels = TraefikLabels::new("myapp".to_owned(), 3000)
            .with_host("example.com".to_owned())
            .with_strip_path(false)
            .generate();

        assert!(!labels.keys().any(|k| k.contains("stripPrefix")));
    }

    // -----------------------------------------------------------------------
    // router_name helper tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_router_name_application() {
        assert_eq!(router_name(DomainType::Application, "myapp", 0), "oxploy-app-myapp-0");
    }

    #[test]
    fn test_router_name_compose() {
        assert_eq!(router_name(DomainType::Compose, "myservice", 1), "oxploy-cmp-myservice-1");
    }

    #[test]
    fn test_router_name_preview() {
        assert_eq!(router_name(DomainType::Preview, "pr-123", 2), "oxploy-prv-pr-123-2");
    }

    // -----------------------------------------------------------------------
    // middleware_name helper tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_middleware_name() {
        assert_eq!(middleware_name("myapp", "auth"), "oxploy-myapp-auth");
        assert_eq!(middleware_name("web", "ratelimit"), "oxploy-web-ratelimit");
    }

    // -----------------------------------------------------------------------
    // Host rule format regression tests (mirrors Dokploy host-rule-format.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_host_rule_correct_parentheses_format() {
        let rule = host_rule("example.com");
        assert_eq!(rule, "Host(`example.com`)");
        // Ensure opening parenthesis is present
        assert!(rule.starts_with("Host("));
        assert!(rule.ends_with("`)"));
    }

    #[test]
    fn test_host_path_rule_correct_parentheses_format() {
        let rule = host_path_rule("example.com", "/api");
        assert_eq!(rule, "Host(`example.com`) && PathPrefix(`/api`)");
        // Ensure both have correct parentheses
        assert!(rule.contains("Host(`example.com`)"));
        assert!(rule.contains("PathPrefix(`/api`)"));
    }

    #[test]
    fn test_host_rule_yaml_roundtrip() {
        let rule = host_rule("example.com");
        let config = TraefikDynamicConfig::new(TraefikHttpConfig::new(
            {
                let mut routers = HashMap::new();
                routers.insert("test-router".to_owned(), TraefikRouter::new(rule.clone(), "test-service".to_owned()));
                routers
            },
            HashMap::new(),
            HashMap::new(),
        ));
        let yaml = serde_yaml::to_string(&config).unwrap();
        let parsed: TraefikDynamicConfig = serde_yaml::from_str(&yaml).unwrap();
        let parsed_rule = &parsed.http.routers.get("test-router").unwrap().rule;
        assert_eq!(parsed_rule, &rule);
        assert!(parsed_rule.contains("Host(`example.com`)"));
    }

    #[test]
    fn test_host_path_rule_yaml_roundtrip() {
        let rule = host_path_rule("example.com", "/api");
        let config = TraefikDynamicConfig::new(TraefikHttpConfig::new(
            {
                let mut routers = HashMap::new();
                routers.insert("test-router".to_owned(), TraefikRouter::new(rule.clone(), "test-service".to_owned()));
                routers
            },
            HashMap::new(),
            HashMap::new(),
        ));
        let yaml = serde_yaml::to_string(&config).unwrap();
        let parsed: TraefikDynamicConfig = serde_yaml::from_str(&yaml).unwrap();
        let parsed_rule = &parsed.http.routers.get("test-router").unwrap().rule;
        assert_eq!(parsed_rule, &rule);
    }

    // -----------------------------------------------------------------------
    // Edge-case domain names (mirrors Dokploy host-rule-format.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_host_rule_subdomain() {
        assert_eq!(host_rule("app.example.com"), "Host(`app.example.com`)");
    }

    #[test]
    fn test_host_rule_deep_subdomain() {
        assert_eq!(host_rule("api.v1.app.example.com"), "Host(`api.v1.app.example.com`)");
    }

    #[test]
    fn test_host_rule_numeric_domain() {
        assert_eq!(host_rule("123.example.com"), "Host(`123.example.com`)");
    }

    #[test]
    fn test_host_rule_hyphenated_domain() {
        assert_eq!(host_rule("my-app.example-host.com"), "Host(`my-app.example-host.com`)");
    }

    #[test]
    fn test_host_rule_localhost() {
        assert_eq!(host_rule("localhost"), "Host(`localhost`)");
    }

    #[test]
    fn test_host_rule_ip_address() {
        assert_eq!(host_rule("192.168.1.100"), "Host(`192.168.1.100`)");
    }

    // -----------------------------------------------------------------------
    // Special characters in paths (mirrors Dokploy host-rule-format.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_path_prefix_simple() {
        let rule = host_path_rule("example.com", "/api");
        assert!(rule.contains("PathPrefix(`/api`)"));
    }

    #[test]
    fn test_path_prefix_nested() {
        let rule = host_path_rule("example.com", "/api/v1/users");
        assert!(rule.contains("PathPrefix(`/api/v1/users`)"));
    }

    #[test]
    fn test_path_prefix_with_hyphen() {
        let rule = host_path_rule("example.com", "/api-v1");
        assert!(rule.contains("PathPrefix(`/api-v1`)"));
    }

    #[test]
    fn test_path_prefix_with_underscore() {
        let rule = host_path_rule("example.com", "/api_v1");
        assert!(rule.contains("PathPrefix(`/api_v1`)"));
    }

    // -----------------------------------------------------------------------
    // Multiple entrypoints produce correct format (mirrors Dokploy host-rule-format.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_web_and_websecure_both_correct_format() {
        let web_rule = host_rule("example.com");
        let websecure_rule = host_rule("example.com");
        // Both should have correct format regardless of entrypoint
        assert!(web_rule.contains("Host(`example.com`)"));
        assert!(websecure_rule.contains("Host(`example.com`)"));
        assert!(!web_rule.contains("Host`"));
        assert!(!websecure_rule.contains("Host`"));
    }
}
